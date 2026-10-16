/**
 * The write law (AGENTS.md, "Fields"): the edits a written value authors against its base, per
 * kind, for the device's record and the deployment's compile alike, so model A compares bytes.
 * A list of plain values is its own identity: the k-th written occurrence of a value is the k-th
 * the base holds (by Convex's index key), then the list law runs over them. A written value that
 * would render past a Convex document's bounds, or a record past `recordCommands` edits, is
 * refused `limitExceeded` (`Fits`). `crates/sequence/src/diff.rs` is the same law, step for step.
 */
import type { Value } from "convex/values";

import { EmbeddedInadmissibleError, EmbeddedInvalidArgumentError } from "../lib/error";
import { LIMITS } from "../lib/limits";
import { Fits } from "./fits";
import { Id, type Writer } from "./id";
import { Key } from "./key";
import { type Change, child, type Edit, minted, type Path } from "./op";
import { type Kind, Schema } from "./schema";
import type { Char, Member, Seq, State } from "./state";
import { advance, scalars, type Text } from "./text/delta";
import { type Fields, Values } from "./values";

/** A count of present slots below each slot. */
class Fenwick {
  readonly #tree: number[];

  constructor(len: number) {
    this.#tree = Array.from({ length: len + 1 }, () => 0);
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

interface Layout {
  readonly slots: Fenwick;
  readonly old: Map<string, number>;
  readonly fresh: Map<number, number>;
  readonly anchors: Set<string>;
}

/** The longest strictly increasing run of `keys`, as indices (the earliest tail kept on ties). */
function lis(keys: readonly number[]): number[] {
  const tails: number[] = [];
  const before: (number | undefined)[] = [];
  keys.forEach((value, at) => {
    let low = 0;
    let high = tails.length;
    while (low < high) {
      const middle = (low + high) >> 1;
      if ((keys[tails[middle] ?? 0] ?? 0) < value) low = middle + 1;
      else high = middle;
    }
    before[at] = low === 0 ? undefined : tails[low - 1];
    if (low === tails.length) tails.push(at);
    else tails[low] = at;
  });
  const out: number[] = [];
  for (let at = tails.at(-1); at !== undefined; at = before[at]) out.push(at);
  return out.reverse();
}

interface Node {
  readonly id: Id | undefined;
  readonly parent: number | undefined;
  readonly value: Value;
}

/** An item's plain fields: its value but `_id`, `children` and the keys its kind declares nested. */
function plain(item: Kind | undefined, value: Value): Value {
  const fields = Values.object(value);
  const out: { [key: string]: Value } = {};
  if (fields === undefined) return out;
  for (const [key, held] of Values.entries(fields))
    if (
      key !== "_id" &&
      key !== "children" &&
      (item === undefined || Schema.field(item, key) === undefined)
    )
      out[key] = held;
  return out;
}

const NONE = "";
const HIGH = 0xd800;
const LOW = 0xdc00;

function nodeKey(index: number | undefined): string {
  return index === undefined ? NONE : String(index);
}

/** Scalars as runs of consecutive ids: each run's first id and its length. */
function runs(ids: readonly Id[]): [Id, number][] {
  const out: [Id, number][] = [];
  for (const id of ids) {
    const last = out.at(-1);
    if (last !== undefined && last[0].add(last[1] - 1).precedes(id)) last[1]++;
    else out.push([id, 1]);
  }
  return out;
}

/** The common prefix and suffix of a text and its written value. */
function trim<T>(
  chars: readonly T[],
  fresh: readonly string[],
  ch: (held: T) => string,
): [number, number] {
  let prefix = 0;
  while (prefix < chars.length && prefix < fresh.length) {
    const held = chars[prefix];
    if (held === undefined || ch(held) !== fresh[prefix]) break;
    prefix++;
  }
  let suffix = 0;
  while (suffix < chars.length - prefix && suffix < fresh.length - prefix) {
    const held = chars[chars.length - 1 - suffix];
    if (held === undefined || ch(held) !== fresh[fresh.length - 1 - suffix]) break;
    suffix++;
  }
  return [prefix, suffix];
}

/** The window between a prefix and a suffix: one delete, then one insert, at its rank. */
function window(old: number, fresh: readonly string[], prefix: number, suffix: number): Change[] {
  const changes: Change[] = [];
  const removed = old - prefix - suffix;
  if (removed > 0) changes.push({ kind: "delete", rank: prefix, len: removed });
  if (fresh.length - suffix > prefix)
    changes.push({
      kind: "insert",
      rank: prefix,
      text: fresh.slice(prefix, fresh.length - suffix).join(""),
    });
  return changes;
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
    private readonly state: State,
    private readonly writer: Writer,
    private clock: number,
  ) {}

  /** The edits `written` authors against `state`'s root, minting `writer`'s clock from `clock`. */
  static edits(state: State, written: Value, writer: Writer, clock: number): Edit[] {
    Fits.check(state.kind, written);
    const diff = new Diff(state, writer, clock);
    diff.#container([], written, false);
    if (diff.edits.length > LIMITS.recordCommands)
      throw new EmbeddedInadmissibleError("limitExceeded", {
        message: `a record holds more than ${LIMITS.recordCommands} commands`,
      });
    return diff.edits;
  }

  /**
   * A text field's write against its base: the changes at its root. It compares UTF-16 units and
   * steps back off a split surrogate pair, so it allocates only the window.
   */
  static textChanges(base: string, written: string): Text[] {
    let prefix = 0;
    while (
      prefix < base.length &&
      prefix < written.length &&
      base.charCodeAt(prefix) === written.charCodeAt(prefix)
    )
      prefix++;
    if (prefix > 0) {
      const code = base.charCodeAt(prefix - 1);
      if (code >= HIGH && code < LOW) prefix--;
    }
    let suffix = 0;
    while (
      suffix < base.length - prefix &&
      suffix < written.length - prefix &&
      base.charCodeAt(base.length - 1 - suffix) === written.charCodeAt(written.length - 1 - suffix)
    )
      suffix++;
    if (suffix > 0) {
      const code = base.charCodeAt(base.length - suffix);
      if (code >= LOW && code <= 0xdfff) suffix--;
    }
    const rank = scalars(base, 0, prefix);
    const removed = scalars(base, prefix, base.length - suffix);
    const changes: Text[] = [];
    if (removed > 0) changes.push({ kind: "delete", rank, len: removed });
    if (written.length - suffix > prefix)
      changes.push({ kind: "insert", rank, text: written.slice(prefix, written.length - suffix) });
    return changes;
  }

  /**
   * A rich text's write against its base on the v2 engine (`arch/v2-interface.md` "richv2"): the
   * text's hunk, then per key in key order each maximal run of the written text's scalars whose
   * written mark differs from what renders there after the hunk (the base's marks on the scalars
   * it keeps, none on those it inserts): a mark of the written value, absent where it retracts.
   * `base.marks` is the base as it renders, `{ from, to, key, value }` over its scalars.
   */
  static richChanges(
    base: {
      readonly text: string;
      readonly marks: readonly {
        readonly from: number;
        readonly to: number;
        readonly key: string;
        readonly value: Value;
      }[];
    },
    written: Value,
  ): Change[] {
    Fits.check({ kind: "rich" }, written);
    if (Values.object(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const text = Values.text(Values.get(written, "text"));
    const hunk = Diff.textChanges(base.text, text);
    const changes: Change[] = [...hunk];
    const old = Array.from(base.text).length;
    const fresh = Array.from(text).length;
    const prefix = hunk[0]?.rank ?? old;
    const removed = hunk.reduce(
      (sum, change) => sum + (change.kind === "delete" ? change.len : 0),
      0,
    );
    const suffix = old - prefix - removed;
    const marked = (
      marks: readonly { from: number; to: number; key: string; value: Value }[],
      len: number,
    ): Map<string, Value>[] => {
      const out: Map<string, Value>[] = Array.from({ length: len }, () => new Map());
      for (const { from, to, key, value } of marks)
        for (let at = from; at < Math.min(to, len); at++) out[at]?.set(key, value);
      return out;
    };
    const held = marked(base.marks, old);
    const none: ReadonlyMap<string, Value> = new Map();
    const shown: ReadonlyMap<string, Value>[] = [
      ...held.slice(0, prefix),
      ...Array.from({ length: fresh - prefix - suffix }, () => none),
      ...held.slice(old - suffix),
    ];
    const wanted = marked(
      Values.items(Values.get(written, "marks")).map((mark) => ({
        from: index(Values.get(mark, "from")),
        to: index(Values.get(mark, "to")),
        key: Values.text(Values.get(mark, "key")),
        value: Values.get(mark, "value") ?? null,
      })),
      fresh,
    );
    const keys = new Set<string>();
    for (const marks of shown) for (const key of marks.keys()) keys.add(key);
    for (const marks of wanted) for (const key of marks.keys()) keys.add(key);
    for (const key of [...keys].sort(Values.compare)) {
      let at = 0;
      while (at < fresh) {
        const want = wanted[at]?.get(key);
        if (Values.equal(want, shown[at]?.get(key))) {
          at++;
          continue;
        }
        const from = at;
        while (
          at < fresh &&
          Values.equal(wanted[at]?.get(key), want) &&
          !Values.equal(shown[at]?.get(key), want)
        )
          at++;
        changes.push({ kind: "mark", from, to: at, key, value: want, covers: [] });
      }
    }
    return changes;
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

  #container(path: Path, written: Value, fresh: boolean): void {
    const kind = Schema.at(this.state.kind, path);
    if (kind === undefined)
      throw new EmbeddedInvalidArgumentError("no field is declared at a path the value writes");
    const base = fresh ? undefined : this.state.get(path);
    switch (kind.kind) {
      case "text":
        if (typeof written !== "string")
          throw new EmbeddedInvalidArgumentError("a text field's value is a string");
        this.#text(path, base?.kind === "text" ? base.chars : [], written);
        return;
      case "rich":
        this.#rich(path, base?.kind === "text" ? base.chars : [], written);
        return;
      case "count":
        this.#count(path, base?.kind === "count" ? base.value : 0, written);
        return;
      case "cell": {
        // A nested cell renders absent until assigned; a field's own renders null.
        const held = base?.kind === "cell" ? base.value : undefined;
        const shown = held === undefined && path.length === 0 ? null : held;
        if (shown === undefined || !Values.equal(shown, written))
          this.#push(path, { kind: "cell", value: written });
        return;
      }
      case "set":
        this.#set(path, base?.kind === "set" ? [...base.members.values()] : [], written);
        return;
      case "map":
        this.#map(path, kind, base?.kind === "map" ? base.fields : new Map(), written, fresh);
        return;
      case "list":
      case "tree":
        this.#seq(path, kind, base?.kind === "seq" ? base.seq : undefined, written);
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

  #set(path: Path, members: Member[], written: Value): void {
    if (!Array.isArray(written))
      throw new EmbeddedInvalidArgumentError("a set's value is an array");
    const held = members.sort((a, b) => Values.bytes(a.key, b.key));
    const wanted = new Map<string, Member>();
    for (const value of written) wanted.set(Key.text(value), { key: Key.of(value), value });
    const heldKeys = new Set(held.map((member) => Key.text(member.value)));
    for (const member of held)
      if (!wanted.has(Key.text(member.value)))
        this.#push(path, { kind: "remove", value: member.value });
    for (const member of [...wanted.values()].sort((a, b) => Values.bytes(a.key, b.key)))
      if (!heldKeys.has(Key.text(member.value)))
        this.#push(path, { kind: "add", value: member.value });
  }

  #map(
    path: Path,
    kind: Kind & { readonly kind: "map" },
    held: ReadonlyMap<string, Value>,
    written: Value,
    item: boolean,
  ): void {
    if (Values.object(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a map's value is an object");
    if (!item) {
      const wrote: Fields = Values.object(plain(kind, written)) ?? {};
      const keys = [...new Set([...held.keys(), ...Object.keys(wrote)])].sort(Values.compare);
      for (const key of keys) {
        const before = held.get(key);
        const after = wrote[key];
        if (after !== undefined && !Values.equal(before, after))
          this.#push(path, { kind: "assign", key, value: after });
        else if (before !== undefined && after === undefined)
          this.#push(path, { kind: "unset", key });
      }
    }
    for (const [key] of kind.fields) {
      const at = child(path, { key });
      const nested = Values.get(written, key);
      if (nested !== undefined) this.#container(at, nested, item);
      else if (!item) {
        const cell = this.state.get(at);
        if (cell?.kind === "cell" && cell.value !== undefined) this.#push(at, { kind: "clear" });
      }
    }
  }

  #text(path: Path, chars: readonly Char[], written: string): void {
    const fresh = Array.from(written);
    const [prefix, suffix] = trim(chars, fresh, (char) => char.ch);
    for (const change of window(chars.length, fresh, prefix, suffix)) this.#push(path, change);
  }

  #rich(path: Path, chars: readonly Char[], written: Value): void {
    if (Values.object(written) === undefined)
      throw new EmbeddedInvalidArgumentError("a rich text's value is { text, marks }");
    const text = Values.text(Values.get(written, "text"));
    const fresh = Array.from(text);
    const [prefix, suffix] = trim(chars, fresh, (char) => char.ch);
    const first = this.clock;
    this.#text(path, chars, text);
    const inserted = fresh.length - prefix - suffix;
    const none: ReadonlyMap<string, Value> = new Map();
    const ids: Id[] = [];
    const shown: ReadonlyMap<string, Value>[] = [];
    for (const char of chars.slice(0, prefix)) {
      ids.push(char.id);
      shown.push(char.marks);
    }
    for (let offset = 0; offset < inserted; offset++) {
      ids.push(new Id(this.writer, first + offset));
      shown.push(none);
    }
    for (const char of chars.slice(chars.length - suffix)) {
      ids.push(char.id);
      shown.push(char.marks);
    }
    const wanted: Map<string, Value>[] = fresh.map(() => new Map());
    for (const mark of Values.items(Values.get(written, "marks"))) {
      const from = index(Values.get(mark, "from"));
      const to = Math.min(index(Values.get(mark, "to")), fresh.length);
      const key = Values.text(Values.get(mark, "key"));
      const value = Values.get(mark, "value") ?? null;
      for (let at = from; at < to; at++) wanted[at]?.set(key, value);
    }
    const keys = new Set<string>();
    for (const marks of shown) for (const key of marks.keys()) keys.add(key);
    for (const marks of wanted) for (const key of marks.keys()) keys.add(key);
    for (const key of [...keys].sort(Values.compare)) {
      let at = 0;
      while (at < fresh.length) {
        const want = wanted[at]?.get(key);
        if (Values.equal(want, shown[at]?.get(key))) {
          at++;
          continue;
        }
        const from = at;
        while (
          at < fresh.length &&
          Values.equal(wanted[at]?.get(key), want) &&
          !Values.equal(shown[at]?.get(key), want)
        )
          at++;
        this.#push(path, {
          kind: "mark",
          from,
          to: at,
          key,
          value: want,
          covers: runs(ids.slice(from, at)),
        });
      }
    }
  }

  /**
   * The written nodes in pre-order, each with its parent among them and the id it names: an `_id`
   * the base holds, or for a list of plain values the base item its value's occurrence matches.
   */
  static #nodes(
    kind: Kind,
    seq: Seq | undefined,
    written: Value,
    baseParent: ReadonlyMap<string, Id | undefined>,
  ): Node[] {
    if (!Array.isArray(written))
      throw new EmbeddedInvalidArgumentError("a list's value is an array");
    const nodes: Node[] = [];
    if (Schema.plain(kind)) {
      const held = new Map<string, Id[]>();
      for (const atom of seq?.list(undefined) ?? []) {
        const key = Key.text(seq?.values.get(atom.id.key) ?? null);
        const queue = held.get(key);
        if (queue === undefined) held.set(key, [atom.id]);
        else queue.push(atom.id);
      }
      // Each queue reversed once, so taking its next occurrence is a pop.
      for (const queue of held.values()) queue.reverse();
      for (const value of written)
        nodes.push({ id: held.get(Key.text(value))?.pop(), parent: undefined, value });
      return nodes;
    }
    const tree = kind.kind === "tree";
    const stack: [number | undefined, readonly Value[], number][] = [[undefined, written, 0]];
    for (;;) {
      const top = stack.pop();
      if (top === undefined) break;
      const [parent, items, at] = top;
      const value = items[at];
      if (value === undefined) continue;
      stack.push([parent, items, at + 1]);
      const named = Values.get(value, "_id");
      let id: Id | undefined;
      if (typeof named === "string") {
        id = Id.parse(named);
        if (id === undefined || !baseParent.has(id.key))
          throw new EmbeddedInvalidArgumentError(`an _id the field does not hold: ${named}`);
      } else if (named !== undefined)
        throw new EmbeddedInvalidArgumentError("an _id is the string a read gave");
      nodes.push({ id, parent, value });
      if (tree) stack.push([nodes.length - 1, Values.items(Values.get(value, "children")), 0]);
    }
    return nodes;
  }

  #seq(path: Path, kind: Kind, seq: Seq | undefined, written: Value): void {
    const tree = kind.kind === "tree";
    const item = Schema.item(kind);
    const list = (parent: Id | undefined) => seq?.list(parent) ?? [];
    const reach: [Id | undefined, Id][] = [];
    const walk: [Id | undefined, number][] = [[undefined, 0]];
    const seen = new Set<string>();
    for (;;) {
      const top = walk.pop();
      if (top === undefined) break;
      const [parent, at] = top;
      const atom = list(parent)[at];
      if (atom === undefined) continue;
      walk.push([parent, at + 1]);
      if (!seen.has(atom.id.key)) {
        seen.add(atom.id.key);
        reach.push([parent, atom.id]);
        if (tree) walk.push([atom.id, 0]);
      }
    }
    const baseParent = new Map<string, Id | undefined>();
    for (const [parent, id] of reach) baseParent.set(id.key, parent);
    const nodes = Diff.#nodes(kind, seq, written, baseParent);
    const node = (at: number): Node => {
      const found = nodes[at];
      if (found === undefined) throw new EmbeddedInvalidArgumentError("a node past the list");
      return found;
    };
    const kept = new Map<string, number>();
    nodes.forEach((held, at) => {
      if (held.id === undefined) return;
      if (kept.has(held.id.key))
        throw new EmbeddedInvalidArgumentError(`an _id written twice: ${held.id.text}`);
      kept.set(held.id.key, at);
    });
    const children = new Map<string, number[]>();
    nodes.forEach((held, at) => {
      const key = nodeKey(held.parent);
      const under = children.get(key);
      if (under === undefined) children.set(key, [at]);
      else under.push(at);
    });
    const value = (held: Node): Value =>
      Schema.plain(kind) ? held.value : plain(item, held.value);
    const layouts = new Map<string, Layout>();
    const layout = (parent: Id | undefined): Layout => {
      const name = parent === undefined ? NONE : parent.key;
      const known = layouts.get(name);
      if (known !== undefined) return known;
      const old = list(parent).map((atom) => atom.id);
      const held = new Map(old.map((id, at) => [id.key, at]));
      const index = parent === undefined ? NONE : kept.get(parent.key);
      const fresh = index === undefined ? [] : (children.get(String(index)) ?? []);
      const staying = fresh.filter((at) => {
        const id = node(at).id;
        if (id === undefined || !baseParent.has(id.key)) return false;
        const under = baseParent.get(id.key);
        return under === undefined
          ? parent === undefined
          : parent !== undefined && under.key === parent.key;
      });
      const keys = staying.map((at) => held.get(node(at).id?.key ?? "") ?? 0);
      const anchors = new Set(lis(keys).map((at) => node(staying[at] ?? 0).id?.key ?? ""));
      const gaps = anchors.size;
      const byGapNew: number[][] = Array.from({ length: gaps + 1 }, () => []);
      let gap = 0;
      for (const at of fresh) {
        const id = node(at).id;
        if (id !== undefined && anchors.has(id.key)) gap++;
        else byGapNew[gap]?.push(at);
      }
      const byGapOld: string[][] = Array.from({ length: gaps + 1 }, () => []);
      const orderAnchor: string[] = [];
      gap = 0;
      for (const id of old) {
        if (anchors.has(id.key)) {
          orderAnchor.push(id.key);
          gap++;
        } else byGapOld[gap]?.push(id.key);
      }
      let slots = 0;
      const oldSlot = new Map<string, number>();
      const newSlot = new Map<number, number>();
      for (let at = 0; at <= gaps; at++) {
        for (const fresh of byGapNew[at] ?? []) newSlot.set(fresh, slots++);
        for (const key of byGapOld[at] ?? []) oldSlot.set(key, slots++);
        const anchor = orderAnchor[at];
        if (anchor !== undefined) oldSlot.set(anchor, slots++);
      }
      const fenwick = new Fenwick(slots);
      for (const slot of oldSlot.values()) fenwick.add(slot, 1);
      const made: Layout = { slots: fenwick, old: oldSlot, fresh: newSlot, anchors };
      layouts.set(name, made);
      return made;
    };
    const mintedIds = new Map<number, Id>();
    const placedUnder = new Map<string, number>();
    const parents: (number | undefined)[] = [undefined, ...nodes.map((_, at) => at)];
    for (const parent of parents) {
      const under = children.get(nodeKey(parent));
      if (under === undefined || under.length === 0) continue;
      const parentId = parent === undefined ? undefined : node(parent).id;
      const existing: { readonly id: Id | undefined } | undefined =
        parent === undefined
          ? { id: undefined }
          : parentId === undefined
            ? undefined
            : { id: parentId };
      let at = 0;
      while (at < under.length) {
        const index = under[at] ?? 0;
        const held = node(index);
        if (held.id === undefined) {
          const values: Value[] = [];
          let rank: number;
          let into: Id | undefined;
          if (existing !== undefined) {
            into = existing.id;
            const made = layout(into);
            rank = made.slots.before(made.fresh.get(index) ?? 0);
          } else {
            into = parent === undefined ? undefined : mintedIds.get(parent);
            rank = placedUnder.get(nodeKey(parent)) ?? 0;
          }
          while (at < under.length && node(under[at] ?? 0).id === undefined) {
            const fresh = under[at] ?? 0;
            if (existing !== undefined) {
              const made = layout(into);
              made.slots.add(made.fresh.get(fresh) ?? 0, 1);
            }
            mintedIds.set(fresh, new Id(this.writer, this.clock + values.length));
            values.push(value(node(fresh)));
            at++;
          }
          if (existing === undefined) placedUnder.set(nodeKey(parent), rank + values.length);
          this.#push(path, { kind: "place", parent: into, rank, values });
          continue;
        }
        const id = held.id;
        const from = baseParent.get(id.key);
        if (existing !== undefined) {
          const into = existing.id;
          const target = layout(into);
          const same =
            from === undefined ? into === undefined : into !== undefined && from.key === into.key;
          if (same && target.anchors.has(id.key)) {
            at++;
            continue;
          }
          const source = layout(from);
          const old = source.old.get(id.key) ?? 0;
          const rankFrom = source.slots.before(old);
          source.slots.add(old, -1);
          const placed = target.fresh.get(index) ?? 0;
          const rankTo = target.slots.before(placed);
          target.slots.add(placed, 1);
          this.#push(path, { kind: "move", from, at: rankFrom, to: into, rank: rankTo, id });
        } else {
          const into = parent === undefined ? undefined : mintedIds.get(parent);
          const source = layout(from);
          const old = source.old.get(id.key) ?? 0;
          const rankFrom = source.slots.before(old);
          source.slots.add(old, -1);
          const rank = placedUnder.get(nodeKey(parent)) ?? 0;
          this.#push(path, { kind: "move", from, at: rankFrom, to: into, rank, id });
          placedUnder.set(nodeKey(parent), rank + 1);
        }
        at++;
      }
    }
    for (const [parent, id] of reach) {
      if (kept.has(id.key) || (parent !== undefined && !kept.has(parent.key))) continue;
      const made = layout(parent);
      const held = made.old.get(id.key) ?? 0;
      const rank = made.slots.before(held);
      made.slots.add(held, -1);
      this.#push(path, { kind: "retract", parent, rank, id });
    }
    if (Schema.plain(kind)) return;
    nodes.forEach((held, at) => {
      const id = held.id ?? mintedIds.get(at);
      if (id === undefined) throw new EmbeddedInvalidArgumentError("a node no id names");
      this.#container(child(path, { item: id }), held.value, held.id === undefined);
    });
  }
}
