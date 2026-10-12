/**
 * A field's visible identity-bearing state (protocol R1): every container at its path, with the
 * ids of what renders, and the canonical ops applied to it by visible rank, each checked against
 * the ids it expects. Beside what renders it keeps only what the sequencer's laws read: which items
 * were retracted, and each placement's tag. A scalar an insert places takes, per key, the mark both
 * its visible neighbours render (the visible rule). `crates/kinds/src/state.rs` is the same.
 */
import type { Scalar, Writer } from "../proto/id";
import { type Canon, child, type Path, pathKey } from "./op";
import { type Kind, Schema } from "./schema";
import { compareBytes, compareText, hex, invariant, type Value, Values } from "./value";

/** The order a placement was made in: its entry's seq (or past every seq) and its op's index. */
export type Tag = readonly [number, number];

/** Tags of a view's own records stand past every canonical seq. */
export const VIEW = 2 ** 50;

const writers = new WeakMap<Writer, string>();

/** An id as a map key. */
export function idKey(id: Scalar): string {
  let writer = writers.get(id.writer);
  if (writer === undefined) {
    writer = hex(id.writer.bytes);
    writers.set(id.writer, writer);
  }
  return `${writer}:${id.clock}`;
}

/** A list's parent as a map key: `""` for the list, or the root. */
export function parentKey(parent: Scalar | undefined): string {
  return parent === undefined ? "" : idKey(parent);
}

export function sameId(a: Scalar | undefined, b: Scalar | undefined): boolean {
  if (a === undefined || b === undefined) return a === b;
  return a.clock === b.clock && (a.writer === b.writer || idKey(a) === idKey(b));
}

/** Order ids as Rust orders `Option<Scalar>`: none first, then by their bytes. */
export function compareIds(a: Scalar | undefined, b: Scalar | undefined): number {
  if (a === undefined || b === undefined)
    return (a === undefined ? 0 : 1) - (b === undefined ? 0 : 1);
  return compareBytes(a.bytes, b.bytes);
}

export interface Atom {
  readonly id: Scalar;
  readonly tag: Tag;
}

export interface Char {
  readonly id: Scalar;
  readonly ch: string;
  readonly marks: Map<string, Value>;
}

/** A list's items, or a tree's nodes under each parent. */
export class Seq {
  readonly lists = new Map<string, Atom[]>();
  /** Each placed item's lists, one per visible placement. */
  readonly at = new Map<string, (Scalar | undefined)[]>();

  list(parent: Scalar | undefined): readonly Atom[] {
    return this.lists.get(parentKey(parent)) ?? [];
  }

  /** Every visible placement of `id`: its list and index. */
  places(id: Scalar): [Scalar | undefined, number][] {
    // `sort` puts `undefined` (the root) last without asking the comparator; Rust orders it first.
    const parents = (this.at.get(idKey(id)) ?? [])
      .map((parent) => ({ parent }))
      .sort((a, b) => compareIds(a.parent, b.parent))
      .map(({ parent }) => parent);
    const out: [Scalar | undefined, number][] = [];
    let last: Scalar | undefined | null = null;
    for (const parent of parents) {
      if (last !== null && compareIds(last, parent) === 0) continue;
      last = parent;
      this.list(parent).forEach((atom, index) => {
        if (sameId(atom.id, id)) out.push([parent, index]);
      });
    }
    return out;
  }

  /** The parent a node is placed under, when it is placed once. */
  parent(id: Scalar): { readonly parent: Scalar | undefined } | undefined {
    const parents = this.at.get(idKey(id));
    return parents?.length === 1 ? { parent: parents[0] } : undefined;
  }

  clone(): Seq {
    const out = new Seq();
    for (const [key, list] of this.lists) out.lists.set(key, [...list]);
    for (const [key, parents] of this.at) out.at.set(key, [...parents]);
    return out;
  }
}

export type Container =
  | { readonly kind: "text"; chars: Char[] }
  | { readonly kind: "seq"; readonly seq: Seq }
  | { readonly kind: "map"; readonly fields: Map<string, Value> }
  | { readonly kind: "set"; readonly members: Map<string, { bytes: Uint8Array; value: Value }> }
  | { readonly kind: "count"; value: number }
  | { readonly kind: "cell"; value: Value };

function fresh(kind: Kind): Container {
  switch (kind.kind) {
    case "text":
    case "rich":
      return { kind: "text", chars: [] };
    case "list":
    case "tree":
      return { kind: "seq", seq: new Seq() };
    case "map":
      return { kind: "map", fields: new Map() };
    case "set":
      return { kind: "set", members: new Map() };
    case "count":
      return { kind: "count", value: 0 };
    case "cell":
      return { kind: "cell", value: null };
  }
}

function copy(container: Container): Container {
  switch (container.kind) {
    case "text":
      return { kind: "text", chars: [...container.chars] };
    case "seq":
      return { kind: "seq", seq: container.seq.clone() };
    case "map":
      return { kind: "map", fields: new Map(container.fields) };
    case "set":
      return { kind: "set", members: new Map(container.members) };
    case "count":
      return { kind: "count", value: container.value };
    case "cell":
      return { kind: "cell", value: container.value };
  }
}

const mismatch = (what: string): never =>
  invariant(`kinds: an op's expected id does not hold (${what})`);

export class State {
  readonly boxes = new Map<string, Container>();
  readonly retracted = new Set<string>();

  constructor(
    readonly kind: Kind,
    empty = true,
  ) {
    if (empty) this.#create([], kind);
  }

  clone(): State {
    const out = new State(this.kind, false);
    for (const [key, container] of this.boxes) out.boxes.set(key, copy(container));
    for (const id of this.retracted) out.retracted.add(id);
    return out;
  }

  #create(path: Path, kind: Kind): void {
    this.boxes.set(pathKey(path), fresh(kind));
    if (kind.kind === "map")
      for (const [key, nested] of kind.fields) this.#create(child(path, { key }), nested);
  }

  get(path: Path): Container | undefined {
    return this.boxes.get(pathKey(path));
  }

  text(path: Path): readonly Char[] {
    const container = this.get(path);
    return container?.kind === "text" ? container.chars : [];
  }

  seq(path: Path): Seq | undefined {
    const container = this.get(path);
    return container?.kind === "seq" ? container.seq : undefined;
  }

  /** The visible length of a text, or of one list of a list or tree. */
  len(path: Path, parent: Scalar | undefined): number {
    const container = this.get(path);
    if (container?.kind === "text") return container.chars.length;
    if (container?.kind === "seq") return container.seq.list(parent).length;
    return 0;
  }

  /** The id at visible rank `rank` of a text or of one list. */
  id(path: Path, parent: Scalar | undefined, rank: number): Scalar | undefined {
    const container = this.get(path);
    if (container?.kind === "text") return container.chars[rank]?.id;
    if (container?.kind === "seq") return container.seq.list(parent)[rank]?.id;
    return undefined;
  }

  /** The id left of rank `rank`, as an insert there expects it. */
  left(path: Path, parent: Scalar | undefined, rank: number): Scalar | undefined {
    return rank === 0 ? undefined : this.id(path, parent, rank - 1);
  }

  /** Apply a canonical op, its expected ids checked first. */
  apply(canon: Canon, tag: Tag): void {
    const path = canon.path;
    const container = this.boxes.get(pathKey(path));
    if (container === undefined) return invariant(`kinds: no container at ${pathKey(path)}`);
    const tree = Schema.at(this.kind, path)?.kind === "tree";
    const op = canon.op;
    const created: [Scalar, Value][] = [];
    const retract: Scalar[] = [];
    if (op.kind === "insert" && container.kind === "text") {
      const chars = container.chars;
      const at = op.rank;
      if (at > chars.length || !sameId(op.left, at === 0 ? undefined : chars[at - 1]?.id))
        return mismatch("insert");
      const inherit = new Map<string, Value>();
      const before = chars[at - 1];
      const after = chars[at];
      if (at > 0 && before !== undefined && after !== undefined)
        for (const [key, value] of before.marks)
          if (Values.equal(after.marks.get(key), value)) inherit.set(key, value);
      const added: Char[] = Array.from(op.text, (ch, offset) => ({
        id: op.first.add(offset),
        ch,
        marks: new Map(inherit),
      }));
      container.chars = [...chars.slice(0, at), ...added, ...chars.slice(at)];
    } else if (op.kind === "delete" && container.kind === "text") {
      const chars = container.chars;
      if (op.rank + op.len > chars.length || !sameId(chars[op.rank]?.id, op.first))
        return mismatch("delete");
      chars.splice(op.rank, op.len);
    } else if (op.kind === "mark" && container.kind === "text") {
      const chars = container.chars;
      const end = op.rank + op.len;
      if (
        op.len === 0 ||
        end > chars.length ||
        !sameId(chars[op.rank]?.id, op.first) ||
        !sameId(chars[end - 1]?.id, op.last)
      )
        return mismatch("mark");
      // A clone shares its chars; a mark writes fresh ones.
      for (let at = op.rank; at < end; at++) {
        const held = chars[at] as Char;
        const marks = new Map(held.marks);
        if (op.value === undefined) marks.delete(op.key);
        else marks.set(op.key, op.value);
        chars[at] = { id: held.id, ch: held.ch, marks };
      }
    } else if (op.kind === "place" && container.kind === "seq") {
      const seq = container.seq;
      const key = parentKey(op.parent);
      let list = seq.lists.get(key);
      if (list === undefined) seq.lists.set(key, (list = []));
      const at = op.rank;
      if (at > list.length || !sameId(op.left, at === 0 ? undefined : list[at - 1]?.id))
        return mismatch("place");
      seq.lists.set(key, [
        ...list.slice(0, at),
        ...op.items.map(([id]): Atom => ({ id, tag })),
        ...list.slice(at),
      ]);
      for (const [id, value] of op.items) {
        const held = seq.at.get(idKey(id));
        if (held === undefined) seq.at.set(idKey(id), [op.parent]);
        else held.push(op.parent);
        if (value !== undefined) created.push([id, value]);
      }
    } else if (op.kind === "unplace" && container.kind === "seq") {
      const seq = container.seq;
      const key = parentKey(op.parent);
      let list = seq.lists.get(key);
      if (list === undefined) seq.lists.set(key, (list = []));
      if (op.rank + op.len > list.length || !sameId(list[op.rank]?.id, op.first))
        return mismatch("unplace");
      const gone = list.splice(op.rank, op.len).map((atom) => atom.id);
      for (const id of gone) {
        const parents = seq.at.get(idKey(id));
        if (parents !== undefined) {
          const index = parents.findIndex((held) => sameId(held, op.parent));
          if (index >= 0) parents.splice(index, 1);
          if (parents.length === 0) seq.at.delete(idKey(id));
        }
        if (op.retract) retract.push(id);
      }
      if (tree)
        for (let at = 0; at < retract.length; at++)
          for (const atom of seq.list(retract[at])) retract.push(atom.id);
    } else if (op.kind === "assign" && container.kind === "map") {
      container.fields.set(op.key, op.value);
    } else if (op.kind === "unset" && container.kind === "map") {
      container.fields.delete(op.key);
    } else if (op.kind === "add" && container.kind === "set") {
      const bytes = Values.bytes(op.value);
      container.members.set(hex(bytes), { bytes, value: op.value });
    } else if (op.kind === "remove" && container.kind === "set") {
      container.members.delete(hex(Values.bytes(op.value)));
    } else if (op.kind === "count" && container.kind === "count") {
      container.value = op.value;
    } else if (op.kind === "cell" && container.kind === "cell") {
      container.value = op.value;
    } else return invariant(`kinds: an op of another kind at ${pathKey(path)}`);
    for (const id of retract) this.retracted.add(idKey(id));
    if (created.length > 0) {
      const item = Schema.item(Schema.at(this.kind, path) ?? { kind: "cell" });
      if (item === undefined) return invariant("kinds: items placed outside a list");
      for (const [id, value] of created) {
        const at = child(path, { item: id });
        this.#create(at, item);
        const fields = this.get(at);
        const plain = Values.object(value);
        if (fields?.kind === "map" && plain !== undefined)
          for (const [key, held] of Object.entries(plain)) fields.fields.set(key, held);
      }
    }
  }

  /** The value an application reads at `path`. */
  render(path: Path): Value {
    const kind = Schema.at(this.kind, path);
    const container = this.get(path);
    if (kind === undefined || container === undefined) return null;
    if (container.kind === "text") {
      const text = container.chars.map((char) => char.ch).join("");
      if (kind.kind === "text") return text;
      const marks: Value[] = markRuns(container.chars).map(([from, to, key, value]) => ({
        from,
        to,
        key,
        value,
      }));
      return { marks, text };
    }
    if (container.kind === "seq") {
      if (kind.kind === "list")
        return container.seq.list(undefined).map((atom) => this.#item(path, atom.id));
      return this.#nodes(path, container.seq, undefined, new Set());
    }
    if (container.kind === "map" && kind.kind === "map") {
      const out: { [key: string]: Value } = {};
      for (const [key, value] of container.fields) out[key] = value;
      for (const [key] of kind.fields) out[key] = this.render(child(path, { key }));
      return out;
    }
    if (container.kind === "set")
      return [...container.members.values()]
        .sort((a, b) => compareBytes(a.bytes, b.bytes))
        .map((member) => member.value);
    if (container.kind === "count") return container.value;
    if (container.kind === "cell") return container.value;
    return null;
  }

  #item(path: Path, id: Scalar): Value {
    const value = this.render(child(path, { item: id }));
    return { ...Values.object(value), _id: hex(id.bytes) };
  }

  #nodes(path: Path, seq: Seq, parent: Scalar | undefined, seen: Set<string>): Value[] {
    const out: Value[] = [];
    for (const atom of seq.list(parent)) {
      const key = idKey(atom.id);
      if (seen.has(key)) continue;
      seen.add(key);
      const node = this.#item(path, atom.id);
      out.push({ ...Values.object(node), children: this.#nodes(path, seq, atom.id, seen) });
    }
    return out;
  }
}

/**
 * A rich text's marks as they render: per key, each maximal run of visible scalars with one value,
 * as `[from, to, key, value]` ordered by `from`, then key.
 */
export function markRuns(chars: readonly Char[]): [number, number, string, Value][] {
  const keys = new Set<string>();
  for (const char of chars) for (const key of char.marks.keys()) keys.add(key);
  const runs: [number, number, string, Value][] = [];
  for (const key of [...keys].sort(compareText)) {
    let open: [number, Value] | undefined;
    chars.forEach((char, at) => {
      const here = char.marks.get(key);
      if (open !== undefined && here !== undefined && Values.equal(open[1], here)) return;
      if (open !== undefined) runs.push([open[0], at, key, open[1]]);
      open = here === undefined ? undefined : [at, here];
    });
    if (open !== undefined)
      runs.push([(open as [number, Value])[0], chars.length, key, (open as [number, Value])[1]]);
  }
  runs.sort((a, b) => a[0] - b[0] || compareText(a[2], b[2]));
  return runs;
}
