/** {@link DiffLaw} */
import type { Value } from "convex/values";

import { EmbeddedInvalidArgumentError, EmbeddedInvariantError } from "../lib/error";
import { checkFits, checkText } from "./fits";
import { Flat, type Placed } from "./flat";
import { Id } from "./id";
import { type Writer } from "./writer";
import { encodeKey, keyText, sameKey } from "./key";
import { type Change, child, type Edit, minted, type Path } from "./op";
import {
  type Kind,
  PRESENCE_PATH,
  emptyValue,
  fieldKind,
  itemKind,
  kindAt,
  plainKind,
} from "./schema";
import { advance, scalars, type Text } from "./text/delta";
import {
  compareBytes,
  compareStrings,
  equalValues,
  valueEntries,
  valueField,
  valueItems,
  valueObject,
  valueText,
} from "./values";
import { Member } from "./leaf";
import type { Leaf } from "./leaf";
import type { Diff as DiffLaw, Omitted, Unwritten } from "../../../../docs/spec/fields/kinds.yaml";
import type { Removed } from "../../../../docs/spec/fields/log.yaml";

export interface Prose {
  render(): string;
  readonly rich: { render(): readonly Rendered[] } | undefined;
  readonly order: { pieces(from: number, to: number): Iterable<readonly [Id, number]> };
}

export interface Base {
  readonly kind: Kind;
  text(path: Path): Prose | undefined;
  count(path: Path): number;
  cell(path: Path): Value | undefined;
  set(path: Path): readonly Leaf[];
  map(path: Path): ReadonlyMap<string, Value>;
  each(path: Path, parent: Id | undefined, visit: (item: Id) => void): void;
  values(path: Path, visit: (value: Value) => void): void;
  same(path: Path, written: Value): boolean;
  sameItem(path: Path, item: Id, written: Value): boolean;
  /** {@link Unwritten} */
  unreached?(path: Path): boolean;
  /** {@link Omitted} */
  unset?(path: Path): boolean | undefined;
  /** {@link Removed} */
  removed?(): boolean;
}

class Fenwick {
  readonly #tree: Int32Array;

  constructor(len: number) {
    this.#tree = new Int32Array(len + 1);
  }

  add(at: number, delta: number): void {
    for (let index = at + 1; index < this.#tree.length; index += index & -index)
      this.#tree[index] = (this.#tree[index] ?? 0) + delta;
  }

  before(at: number): number {
    let sum = 0;
    for (let index = at; index > 0; index -= index & -index) sum += this.#tree[index] ?? 0;
    return sum;
  }
}

const NONE = -1;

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

class Lists {
  readonly ids: Id[] = [];
  readonly #index = new Map<string, number>();
  readonly #items: number[] = [];
  #flat = new Int32Array(0);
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

  id(item: number): Id | undefined {
    return item === NONE ? undefined : this.ids[item];
  }

  find(id: Id): number | undefined {
    return this.#index.get(id.key);
  }
}

interface Node {
  readonly id: number;
  readonly parent: number;
  readonly value: Value;
}

class Children {
  readonly #indices: Int32Array;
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

interface Shape {
  readonly written: Children;
  readonly kept: Int32Array;
  readonly parent: Int32Array;
  readonly reached: Uint8Array;
}

const under = (shape: Shape, item: number, parent: number): boolean =>
  shape.reached[item] === 1 && shape.parent[item] === parent;

class Layouts {
  readonly by = new Map<number, Fenwick>();
  readonly old: Int32Array;
  readonly fresh: Int32Array;
  readonly #anchor: Uint8Array;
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

  slots(parent: number): Fenwick {
    this.lay(parent);
    const slots = this.by.get(parent);
    if (slots === undefined) throw new EmbeddedInvariantError("sequence: a list without a layout");
    return slots;
  }

  /** {@link DiffLaw} */
  lay(parent: number): void {
    if (this.by.has(parent)) return;
    const { lists, nodes, shape } = this;
    const old = lists.of(parent);
    const index = parent === NONE ? NONE : (shape.kept[parent] ?? NONE);
    const written: Int32Array =
      parent !== NONE && index === NONE ? new Int32Array(0) : shape.written.of(index);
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

const plainKey = (item: Kind | undefined, key: string, tree: boolean): boolean =>
  key !== "_id" &&
  !(tree && key === "parent") &&
  (item === undefined || fieldKind(item, key) === undefined);

function plain(item: Kind | undefined, tree: boolean, value: Value): Value {
  const fields = valueObject(value);
  const out: { [key: string]: Value } = {};
  if (fields === undefined) return out;
  for (const [key, held] of valueEntries(fields)) if (plainKey(item, key, tree)) out[key] = held;
  return out;
}

const HIGH = 0xd800;
const LOW = 0xdc00;

class Covers {
  readonly runs: [Id, number][] = [];

  push(first: Id, len: number): void {
    if (len === 0) return;
    const last = this.runs.at(-1);
    if (last !== undefined && last[0].add(last[1] - 1).precedes(first)) last[1] += len;
    else this.runs.push([first, len]);
  }
}

function before(text: string, end: number): readonly [number, number] {
  const low = text.charCodeAt(end - 1);
  if (low >= LOW && low <= 0xdfff && end >= 2) {
    const high = text.charCodeAt(end - 2);
    if (high >= HIGH && high < LOW) return [text.codePointAt(end - 2) ?? low, 2];
  }
  return [low, 1];
}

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

class Trim {
  readonly old: number;
  readonly fresh: number;
  readonly prefix: number;
  readonly suffix: number;
  readonly from: number;
  readonly to: number;

  constructor(base: string, written: string) {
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
    this.old = shared + count(base, at, end);
    this.fresh = shared + count(written, from, to);
    this.prefix = prefix;
    this.suffix = suffix;
    this.from = from;
    this.to = to;
  }

  changes(written: string): Change[] {
    const changes: Change[] = [];
    const removed = this.old - this.prefix - this.suffix;
    if (removed > 0) changes.push({ kind: "delete", rank: this.prefix, len: removed });
    if (this.to > this.from)
      changes.push({ kind: "insert", rank: this.prefix, text: written.slice(this.from, this.to) });
    return changes;
  }
}

class Hunk {
  readonly prefix: number;
  readonly suffix: number;
  readonly rank: number;
  readonly removed: number;
  readonly inserted: number;
  readonly after: number;

  constructor(base: string, written: string) {
    let prefix = 0;
    let rank = 0;
    let previous = NaN;
    let ahead = NaN;
    let unit = written.length > 0 ? written.charCodeAt(0) : NaN;
    while (prefix < base.length && prefix < written.length && base.charCodeAt(prefix) === unit) {
      const next = prefix + 1 < written.length ? written.charCodeAt(prefix + 1) : NaN;
      if (!(trailing(unit) && leading(previous))) rank++;
      ahead = previous;
      previous = unit;
      unit = next;
      prefix++;
    }
    if (prefix > 0 && leading(previous)) {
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
      if (!(trailing(last) && leading(next))) after++;
      behind = following;
      following = last;
      last = next;
      suffix++;
    }
    if (suffix > 0 && trailing(following)) {
      if (!leading(last)) after--;
      suffix--;
      last = following;
      following = behind;
    }
    const to = written.length - suffix;
    let inserted = 0;
    for (let at = prefix, prior = previous, held = unit; at < to; at++) {
      const next = at + 1 < to ? written.charCodeAt(at + 1) : following;
      if (!(trailing(held) && leading(prior) && at > prefix)) inserted++;
      prior = held;
      held = next;
    }
    this.prefix = prefix;
    this.suffix = suffix;
    this.rank = rank;
    this.removed = scalars(base, prefix, base.length - suffix);
    this.inserted = inserted;
    this.after = after;
  }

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

type Stretch = readonly [number, number, Value];

export type Rendered = readonly [number, number, string, Value];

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

  /** {@link DiffLaw} */
  static edits(base: Base, written: Value, writer: Writer, clock: number): Edit[] {
    checkFits(base.kind, written);
    const diff = new Diff(base, writer, clock);
    const empty = emptyValue(base.kind);
    const removed = base.removed?.() === true;
    if (written === null && empty !== undefined) {
      diff.#container([], empty, false);
      if (!removed) diff.#push(PRESENCE_PATH, { kind: "clear" });
    } else {
      diff.#container([], written, false);
      if (
        empty !== undefined &&
        equalValues(written, empty) &&
        (removed || base.unreached?.([]) === true)
      )
        diff.#push(PRESENCE_PATH, { kind: "cell", value: null });
    }
    return diff.edits;
  }

  /** {@link DiffLaw} */
  static textChanges(base: string, written: string): Text[] {
    checkText(written);
    return new Hunk(base, written).changes(written);
  }

  /** {@link DiffLaw} */
  static richChanges(base: Value | undefined, value: Value | undefined): Change[] {
    const written = value ?? { marks: [], text: "" };
    checkFits({ kind: "rich" }, written);
    if (valueObject(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const text = valueText(valueField(written, "text"));
    const hunk = new Hunk(valueText(valueField(base ?? {}, "text")), text);
    const changes: Change[] = hunk.changes(text);
    const old = hunk.rank + hunk.removed + hunk.after;
    const fresh = hunk.rank + hunk.inserted + hunk.after;
    const prefix = changes.length > 0 ? hunk.rank : old;
    const suffix = old - prefix - hunk.removed;
    const held = valueItems(valueField(base ?? {}, "marks")).flatMap((mark): Rendered[] => {
      const fields = valueObject(mark);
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

  /** {@link DiffLaw} */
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
    valueItems(valueField(written, "marks")).forEach((mark, order) => {
      const key = valueText(valueField(mark, "key"));
      let list = marks.get(key);
      if (list === undefined) marks.set(key, (list = []));
      list.push([
        index(valueField(mark, "from")),
        Math.min(index(valueField(mark, "to")), fresh),
        valueField(mark, "value") ?? null,
        order,
      ]);
    });
    const out: [number, number, string, Value | undefined][] = [];
    const keys = [...new Set([...shown.keys(), ...marks.keys()])].sort(compareStrings);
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
        if (equalValues(wants, hasAt.at(from))) {
          flush();
          continue;
        }
        if (run !== undefined && equalValues(run[2], wants)) run[1] = to;
        else {
          flush();
          run = [from, to, wants];
        }
      }
      flush();
    }
    return out;
  }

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

  #container(path: Path, written: Value, fresh: boolean): void {
    const base = this.base;
    const kind = kindAt(base.kind, path);
    if (kind === undefined)
      throw new EmbeddedInvalidArgumentError("no field is declared at a path the value writes");
    switch (kind.kind) {
      case "text":
        if (typeof written !== "string")
          throw new EmbeddedInvalidArgumentError("a text field's value is a string");
        for (const change of new Trim(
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
        const held = fresh ? undefined : base.cell(path);
        const shown = held === undefined && path.length === 0 ? null : held;
        if (shown === undefined || !equalValues(shown, written))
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

  #set(path: Path, held: readonly Leaf[], written: Value): void {
    if (!Array.isArray(written))
      throw new EmbeddedInvalidArgumentError("a set's value is an array");
    const sorted = written
      .map((value) => ({ key: encodeKey(value), value }))
      .sort((a, b) => compareBytes(a.key, b.key));
    const wanted: { readonly key: Uint8Array; readonly value: Value }[] = [];
    for (const member of sorted) {
      const last = wanted[wanted.length - 1];
      if (last !== undefined && compareBytes(last.key, member.key) === 0) wanted.pop();
      wanted.push(member);
    }
    let next = 0;
    for (const leaf of held) {
      let found = wanted[next];
      while (found !== undefined && compareBytes(found.key, leaf.key) < 0) {
        next += 1;
        found = wanted[next];
      }
      if (found === undefined || compareBytes(found.key, leaf.key) !== 0)
        this.#push(path, { kind: "remove", value: Member.decode(leaf) });
    }
    let at = 0;
    for (const { key, value } of wanted) {
      let leaf = held[at];
      while (leaf !== undefined && compareBytes(leaf.key, key) < 0) {
        at += 1;
        leaf = held[at];
      }
      if (leaf === undefined || compareBytes(leaf.key, key) !== 0)
        this.#push(path, { kind: "add", value });
    }
  }

  #map(path: Path, kind: Kind & { readonly kind: "map" }, written: Value, fresh: boolean): void {
    if (valueObject(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a map's value is an object");
    const base = this.base;
    if (!fresh) {
      const held = base.map(path);
      const fields = valueObject(written) ?? {};
      const up = kindAt(base.kind, path.slice(0, -1));
      const node = path.length > 0 && up?.kind === "tree";
      const wrote = (key: string): Value | undefined =>
        Object.hasOwn(fields, key) && plainKey(kind, key, node) ? fields[key] : undefined;
      const changed: (readonly [string, Change])[] = [];
      for (const key in fields) {
        const after = wrote(key);
        if (after !== undefined && !equalValues(held.get(key), after))
          changed.push([key, { kind: "assign", key, value: after }]);
      }
      for (const [key, before] of held)
        if (
          before !== undefined &&
          wrote(key) === undefined &&
          (fieldKind(kind, key) === undefined || valueField(written, key) === undefined)
        )
          changed.push([key, { kind: "unset", key }]);
      changed.sort(([a], [b]) => compareStrings(a, b));
      for (const [, change] of changed) this.#push(path, change);
    }
    for (const [key, declared] of kind.fields) {
      const at = child(path, { key });
      const nested = valueField(written, key);
      if (nested !== undefined) {
        if (fresh || !base.same(at, nested)) {
          this.#container(at, nested, fresh);
          const empty = emptyValue(declared);
          if (
            empty !== undefined &&
            equalValues(nested, empty) &&
            (base.unreached?.(at) === true || base.unset?.(at) === true)
          )
            this.#push(path, { kind: "assign", key, value: empty });
        }
      } else if (fresh) continue;
      else if (base.cell(at) !== undefined) this.#push(at, { kind: "clear" });
      else {
        const unset = base.unset?.(at);
        const empty = emptyValue(declared);
        if (unset !== undefined && empty !== undefined) {
          this.#container(at, empty, false);
          if (!unset && !base.map(path).has(key)) this.#push(path, { kind: "unset", key });
        }
      }
    }
  }

  #rich(path: Path, base: Prose | undefined, written: Value): void {
    if (valueObject(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const text = valueText(valueField(written, "text"));
    const trim = new Trim(base?.render() ?? "", text);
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

  #nodes(path: Path, kind: Kind, lists: Lists, written: Value, reached: Uint8Array): Node[] {
    if (!Array.isArray(written))
      throw new EmbeddedInvalidArgumentError("a list's value is an array");
    const nodes: Node[] = [];
    if (plainKind(kind)) {
      const held = new Map<string, number[]>();
      const base = lists.of(NONE);
      let at = 0;
      let front = 0;
      let trimming = true;
      this.base.values(path, (value) => {
        const item = base[at];
        at += 1;
        if (item === undefined) return;
        if (trimming) {
          if (front < written.length && sameKey(value, written[front] ?? null)) {
            front += 1;
            return;
          }
          trimming = false;
        }
        const key = keyText(value);
        const queue = held.get(key);
        if (queue === undefined) held.set(key, [item]);
        else queue.push(item);
      });
      for (const queue of held.values()) queue.reverse();
      written.forEach((value, at) => {
        const id = at < front ? (base[at] ?? NONE) : (held.get(keyText(value))?.pop() ?? NONE);
        nodes.push({ id, parent: NONE, value });
      });
      return nodes;
    }
    const ordered: readonly Placed[] =
      kind.kind === "tree" ? Flat.decode(written) : written.map((value) => [value, undefined]);
    for (const [value, parent] of ordered) {
      const named = valueField(value, "_id");
      let id = NONE;
      if (typeof named === "string") {
        const parsed = Id.parse(named);
        const item = parsed === undefined ? undefined : lists.find(parsed);
        if (item === undefined || reached[item] !== 1)
          throw new EmbeddedInvalidArgumentError(`an _id the field does not hold: ${named}`);
        id = item;
      } else if (named !== undefined)
        throw new EmbeddedInvalidArgumentError("an _id is the string a read gave");
      nodes.push({ id, parent: parent ?? NONE, value });
    }
    return nodes;
  }

  #seq(path: Path, kind: Kind, fresh: boolean, written: Value): void {
    const tree = kind.kind === "tree";
    const item = itemKind(kind);
    const lists = fresh ? new Lists() : Lists.read(this.base, path, tree);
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
      plainKind(kind) ? node.value : plain(item, tree, node.value);
    const layouts = new Layouts(lists, nodes, shape);
    const minted = new Map<number, Id>();
    const placedUnder = new Map<number, number>();
    const writer = this.writer;
    const node = (at: number): Node => {
      const found = nodes[at];
      if (found === undefined) throw new EmbeddedInvariantError("sequence: a node past the list");
      return found;
    };
    for (let parent = NONE; parent < nodes.length; parent++) {
      const written = children.of(parent);
      if (written.length === 0) continue;
      const existing =
        parent === NONE ? NONE : node(parent).id === NONE ? undefined : node(parent).id;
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
    if (plainKind(kind)) return;
    nodes.forEach((held, index) => {
      const known = lists.id(held.id);
      if (known !== undefined && this.base.sameItem(path, known, held.value)) return;
      const id = known ?? minted.get(index);
      if (id === undefined) throw new EmbeddedInvariantError("sequence: a node no id names");
      this.#container(child(path, { item: id }), held.value, known === undefined);
    });
  }
}
