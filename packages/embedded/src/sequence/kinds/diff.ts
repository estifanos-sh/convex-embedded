/**
 * The write law (AGENTS.md, "Fields"): the edits a written value authors against its base, per
 * kind, for the device's record and the deployment's compile alike, so model A compares bytes.
 * `crates/sequence/src/diff.rs` is the same law, step for step.
 */
import { Scalar, type Writer } from "../proto/id";
import { type Change, child, type Edit, minted, type Path } from "./op";
import { type Kind, Schema } from "./schema";
import { type Char, idKey, type Seq, type State } from "./state";
import { compareBytes, compareText, hex, invariant, unhex, type Value, Values } from "./value";

/** A count of present slots below each slot. */
class Fenwick {
  readonly #tree: number[];

  constructor(len: number) {
    this.#tree = Array.from({ length: len + 1 }, () => 0);
  }

  add(at: number, delta: number): void {
    for (let index = at + 1; index < this.#tree.length; index += index & -index)
      this.#tree[index] = (this.#tree[index] as number) + delta;
  }

  before(at: number): number {
    let sum = 0;
    for (let index = at; index > 0; index -= index & -index) sum += this.#tree[index] as number;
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
      if ((keys[tails[middle] as number] as number) < value) low = middle + 1;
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
  readonly id: Scalar | undefined;
  readonly parent: number | undefined;
  readonly value: Value;
}

function plain(item: Kind | undefined, value: Value): Value {
  const fields = Values.object(value);
  const out: { [key: string]: Value } = {};
  if (fields === undefined) return out;
  for (const [key, held] of Object.entries(fields))
    if (
      key !== "_id" &&
      key !== "children" &&
      (item === undefined || Schema.field(item, key) === undefined)
    )
      out[key] = held;
  return out;
}

const NONE = "";

function nodeKey(index: number | undefined): string {
  return index === undefined ? NONE : String(index);
}

/** Scalars as runs of consecutive ids: each run's first id and its length. */
function runs(ids: readonly Scalar[]): [Scalar, number][] {
  const out: [Scalar, number][] = [];
  for (const id of ids) {
    const last = out.at(-1);
    if (last !== undefined && last[0].add(last[1] - 1).precedes(id)) last[1]++;
    else out.push([id, 1]);
  }
  return out;
}

/** The common prefix and suffix of a text and its written value. */
function trim(chars: readonly Char[], fresh: readonly string[]): [number, number] {
  let prefix = 0;
  while (prefix < chars.length && prefix < fresh.length && chars[prefix]?.ch === fresh[prefix])
    prefix++;
  let suffix = 0;
  while (
    suffix < chars.length - prefix &&
    suffix < fresh.length - prefix &&
    chars[chars.length - 1 - suffix]?.ch === fresh[fresh.length - 1 - suffix]
  )
    suffix++;
  return [prefix, suffix];
}

function index(value: number): number {
  return value <= 0 ? 0 : Math.round(value);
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
    const diff = new Diff(state, writer, clock);
    diff.#container([], written, false);
    return diff.edits;
  }

  #push(path: Path, change: Change): void {
    const edit = { path, change };
    this.clock += minted(edit);
    this.edits.push(edit);
  }

  #container(path: Path, written: Value, fresh: boolean): void {
    const kind = Schema.at(this.state.kind, path);
    if (kind === undefined) return invariant("kinds: no kind at a path");
    const base = fresh ? undefined : this.state.get(path);
    switch (kind.kind) {
      case "text":
        this.#text(path, base?.kind === "text" ? base.chars : [], Values.text(written));
        return;
      case "rich":
        this.#rich(path, base?.kind === "text" ? base.chars : [], written);
        return;
      case "count": {
        const held = base?.kind === "count" ? base.value : 0;
        const value = Values.number(written);
        if (!Object.is(value, held)) this.#push(path, { kind: "count", delta: value - held });
        return;
      }
      case "cell": {
        const held = base?.kind === "cell" ? base.value : null;
        if (!Values.equal(held, written)) this.#push(path, { kind: "cell", value: written });
        return;
      }
      case "set": {
        const held =
          base?.kind === "set"
            ? [...base.members.values()]
            : ([] as { bytes: Uint8Array; value: Value }[]);
        held.sort((a, b) => compareBytes(a.bytes, b.bytes));
        const wanted = new Map<string, { bytes: Uint8Array; value: Value }>();
        for (const value of Values.items(written)) {
          const bytes = Values.bytes(value);
          wanted.set(hex(bytes), { bytes, value });
        }
        const heldKeys = new Set(held.map((member) => hex(member.bytes)));
        for (const member of held)
          if (!wanted.has(hex(member.bytes)))
            this.#push(path, { kind: "remove", value: member.value });
        for (const member of [...wanted.values()].sort((a, b) => compareBytes(a.bytes, b.bytes)))
          if (!heldKeys.has(hex(member.bytes)))
            this.#push(path, { kind: "add", value: member.value });
        return;
      }
      case "map":
        this.#map(
          path,
          kind,
          base?.kind === "map" ? base.fields : new Map(),
          written,
          fresh,
          base === undefined,
        );
        return;
      case "list":
      case "tree":
        this.#seq(path, kind, base?.kind === "seq" ? base.seq : undefined, written);
        return;
    }
  }

  #map(
    path: Path,
    kind: Kind & { readonly kind: "map" },
    held: ReadonlyMap<string, Value>,
    written: Value,
    item: boolean,
    missing: boolean,
  ): void {
    if (!item) {
      const wrote = Values.object(plain(kind, written)) ?? {};
      const keys = [...new Set([...held.keys(), ...Object.keys(wrote)])].sort(compareText);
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
      const nested = Values.get(written, key);
      if (nested !== undefined) this.#container(child(path, { key }), nested, item && missing);
    }
  }

  #text(path: Path, chars: readonly Char[], written: string): void {
    const fresh = Array.from(written);
    const [prefix, suffix] = trim(chars, fresh);
    const removed = chars.length - prefix - suffix;
    if (removed > 0) this.#push(path, { kind: "delete", rank: prefix, len: removed });
    if (fresh.length - suffix > prefix)
      this.#push(path, {
        kind: "insert",
        rank: prefix,
        text: fresh.slice(prefix, fresh.length - suffix).join(""),
      });
  }

  #rich(path: Path, chars: readonly Char[], written: Value): void {
    const text = Values.text(Values.get(written, "text"));
    const fresh = Array.from(text);
    const [prefix, suffix] = trim(chars, fresh);
    const first = this.clock;
    this.#text(path, chars, text);
    const inserted = fresh.length - prefix - suffix;
    const none: ReadonlyMap<string, Value> = new Map();
    const ids: Scalar[] = [];
    const shown: ReadonlyMap<string, Value>[] = [];
    for (const char of chars.slice(0, prefix)) {
      ids.push(char.id);
      shown.push(char.marks);
    }
    for (let offset = 0; offset < inserted; offset++) {
      ids.push(new Scalar(this.writer, first + offset));
      shown.push(none);
    }
    for (const char of chars.slice(chars.length - suffix)) {
      ids.push(char.id);
      shown.push(char.marks);
    }
    const wanted: Map<string, Value>[] = fresh.map(() => new Map());
    for (const mark of Values.items(Values.get(written, "marks"))) {
      const from = index(Values.number(Values.get(mark, "from")));
      const to = Math.min(index(Values.number(Values.get(mark, "to"))), fresh.length);
      const key = Values.text(Values.get(mark, "key"));
      const value = Values.get(mark, "value") ?? null;
      for (let at = from; at < to; at++) (wanted[at] as Map<string, Value>).set(key, value);
    }
    const keys = new Set<string>();
    for (const marks of shown) for (const key of marks.keys()) keys.add(key);
    for (const marks of wanted) for (const key of marks.keys()) keys.add(key);
    for (const key of [...keys].sort(compareText)) {
      let at = 0;
      while (at < fresh.length) {
        const want = (wanted[at] as Map<string, Value>).get(key);
        if (Values.equal(want, (shown[at] as ReadonlyMap<string, Value>).get(key))) {
          at++;
          continue;
        }
        const from = at;
        while (
          at < fresh.length &&
          Values.equal((wanted[at] as Map<string, Value>).get(key), want) &&
          !Values.equal((shown[at] as ReadonlyMap<string, Value>).get(key), want)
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

  #seq(path: Path, kind: Kind, seq: Seq | undefined, written: Value): void {
    const tree = kind.kind === "tree";
    const item = Schema.item(kind);
    const nodes: Node[] = [];
    const stack: [number | undefined, readonly Value[], number][] = [
      [undefined, Values.items(written), 0],
    ];
    for (;;) {
      const top = stack.pop();
      if (top === undefined) break;
      const [parent, items, at] = top;
      const value = items[at];
      if (value === undefined) continue;
      stack.push([parent, items, at + 1]);
      const named = Values.get(value, "_id");
      let id: Scalar | undefined;
      if (typeof named === "string") {
        id = unhex(named);
        if (id === undefined) return invariant(`kinds: an _id that names no item (${named})`);
      }
      nodes.push({ id, parent, value });
      if (tree) stack.push([nodes.length - 1, Values.items(Values.get(value, "children")), 0]);
    }
    const list = (parent: Scalar | undefined) => seq?.list(parent) ?? [];
    const reach: [Scalar | undefined, Scalar][] = [];
    const walk: [Scalar | undefined, number][] = [[undefined, 0]];
    const seen = new Set<string>();
    for (;;) {
      const top = walk.pop();
      if (top === undefined) break;
      const [parent, at] = top;
      const atom = list(parent)[at];
      if (atom === undefined) continue;
      walk.push([parent, at + 1]);
      const key = idKey(atom.id);
      if (!seen.has(key)) {
        seen.add(key);
        reach.push([parent, atom.id]);
        if (tree) walk.push([atom.id, 0]);
      }
    }
    const baseParent = new Map<string, Scalar | undefined>();
    for (const [parent, id] of reach) baseParent.set(idKey(id), parent);
    const kept = new Map<string, number>();
    nodes.forEach((node, at) => {
      if (node.id === undefined) return;
      const key = idKey(node.id);
      if (!baseParent.has(key) || kept.has(key))
        invariant("kinds: an _id the base does not hold once");
      kept.set(key, at);
    });
    const children = new Map<string, number[]>();
    nodes.forEach((node, at) => {
      const key = nodeKey(node.parent);
      const held = children.get(key);
      if (held === undefined) children.set(key, [at]);
      else held.push(at);
    });
    const layouts = new Map<string, Layout>();
    const layout = (parent: Scalar | undefined): Layout => {
      const name = parent === undefined ? NONE : idKey(parent);
      const known = layouts.get(name);
      if (known !== undefined) return known;
      const old = list(parent).map((atom) => atom.id);
      const held = new Map(old.map((id, at) => [idKey(id), at]));
      const index = parent === undefined ? NONE : kept.get(idKey(parent));
      const fresh =
        index === undefined
          ? []
          : (children.get(typeof index === "number" ? String(index) : index) ?? []);
      const staying = fresh.filter((at) => {
        const id = (nodes[at] as Node).id;
        if (id === undefined) return false;
        const under = baseParent.get(idKey(id));
        return (
          baseParent.has(idKey(id)) &&
          (under === undefined
            ? parent === undefined
            : parent !== undefined && idKey(under) === idKey(parent))
        );
      });
      const keys = staying.map((at) => held.get(idKey((nodes[at] as Node).id as Scalar)) ?? 0);
      const anchors = new Set(
        lis(keys).map((at) => idKey((nodes[staying[at] as number] as Node).id as Scalar)),
      );
      const gaps = anchors.size;
      const byGapNew: number[][] = Array.from({ length: gaps + 1 }, () => []);
      let gap = 0;
      for (const at of fresh) {
        const id = (nodes[at] as Node).id;
        if (id !== undefined && anchors.has(idKey(id))) gap++;
        else (byGapNew[gap] as number[]).push(at);
      }
      const byGapOld: string[][] = Array.from({ length: gaps + 1 }, () => []);
      const orderAnchor: string[] = [];
      gap = 0;
      for (const id of old) {
        const key = idKey(id);
        if (anchors.has(key)) {
          orderAnchor.push(key);
          gap++;
        } else (byGapOld[gap] as string[]).push(key);
      }
      let slots = 0;
      const oldSlot = new Map<string, number>();
      const newSlot = new Map<number, number>();
      for (let at = 0; at <= gaps; at++) {
        for (const node of byGapNew[at] as number[]) newSlot.set(node, slots++);
        for (const key of byGapOld[at] as string[]) oldSlot.set(key, slots++);
        const anchor = orderAnchor[at];
        if (anchor !== undefined) oldSlot.set(anchor, slots++);
      }
      const fenwick = new Fenwick(slots);
      for (const slot of oldSlot.values()) fenwick.add(slot, 1);
      const made: Layout = { slots: fenwick, old: oldSlot, fresh: newSlot, anchors };
      layouts.set(name, made);
      return made;
    };
    const mintedIds = new Map<number, Scalar>();
    const placedUnder = new Map<string, number>();
    const parents: (number | undefined)[] = [undefined, ...nodes.map((_, at) => at)];
    for (const parent of parents) {
      const under = children.get(nodeKey(parent));
      if (under === undefined || under.length === 0) continue;
      const existing: { readonly id: Scalar | undefined } | undefined =
        parent === undefined
          ? { id: undefined }
          : (nodes[parent] as Node).id === undefined
            ? undefined
            : { id: (nodes[parent] as Node).id };
      let at = 0;
      while (at < under.length) {
        const index = under[at] as number;
        const node = nodes[index] as Node;
        if (node.id === undefined) {
          const values: Value[] = [];
          let rank: number;
          let into: Scalar | undefined;
          if (existing !== undefined) {
            into = existing.id;
            const made = layout(into);
            rank = made.slots.before(made.fresh.get(index) as number);
          } else {
            into = mintedIds.get(parent as number);
            rank = placedUnder.get(nodeKey(parent)) ?? 0;
          }
          while (at < under.length && (nodes[under[at] as number] as Node).id === undefined) {
            const fresh = under[at] as number;
            if (existing !== undefined) {
              const made = layout(into);
              made.slots.add(made.fresh.get(fresh) as number, 1);
            }
            mintedIds.set(fresh, new Scalar(this.writer, this.clock + values.length));
            values.push(plain(item, (nodes[fresh] as Node).value));
            at++;
          }
          if (existing === undefined) placedUnder.set(nodeKey(parent), rank + values.length);
          this.#push(path, { kind: "place", parent: into, rank, values });
          continue;
        }
        const id = node.id;
        const from = baseParent.get(idKey(id));
        if (existing !== undefined) {
          const into = existing.id;
          const target = layout(into);
          const same =
            from === undefined
              ? into === undefined
              : into !== undefined && idKey(from) === idKey(into);
          if (same && target.anchors.has(idKey(id))) {
            at++;
            continue;
          }
          const source = layout(from);
          const old = source.old.get(idKey(id)) as number;
          const rankFrom = source.slots.before(old);
          source.slots.add(old, -1);
          const slot = target.fresh.get(index) as number;
          const rankTo = target.slots.before(slot);
          target.slots.add(slot, 1);
          this.#push(path, { kind: "move", from, at: rankFrom, to: into, rank: rankTo, id });
        } else {
          const into = mintedIds.get(parent as number);
          const source = layout(from);
          const old = source.old.get(idKey(id)) as number;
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
      if (kept.has(idKey(id)) || (parent !== undefined && !kept.has(idKey(parent)))) continue;
      const made = layout(parent);
      const slot = made.old.get(idKey(id)) as number;
      const rank = made.slots.before(slot);
      made.slots.add(slot, -1);
      this.#push(path, { kind: "retract", parent, rank, id });
    }
    nodes.forEach((node, at) => {
      const id = node.id ?? (mintedIds.get(at) as Scalar);
      this.#container(child(path, { item: id }), node.value, node.id === undefined);
    });
  }
}
