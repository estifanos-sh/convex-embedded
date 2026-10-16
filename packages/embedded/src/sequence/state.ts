/**
 * A field's visible identity-bearing state (protocol R1): every container at its path, with the
 * ids of what renders, and the canonical ops applied to it by visible rank, each checked against
 * the ids it expects. Beside what renders it keeps only what the sequencer's laws read: which items
 * were retracted, and each placement's tag. A rich text's marks are kept per scalar as they render:
 * a mark covers exactly the scalars its author marked, and a scalar an insert places carries no
 * mark but those its own author's write gave it. `crates/sequence/src/state.rs` is the same.
 */
import type { Value } from "convex/values";

import { EmbeddedInvariantError } from "../lib/error";
import type { Base } from "./diff";
import { Id } from "./id";
import { Key } from "./key";
import { type Canon, child, type Path, pathKey } from "./op";
import { type Kind, Schema } from "./schema";
import { Values } from "./values";

/** The order a placement was made in: its entry's seq (or past every seq) and its op's index. */
export type Tag = readonly [number, number];

/** Tags of a view's own records stand past every canonical seq. */
export const VIEW = 2 ** 50;

/** A list's parent as a map key: `""` for the list, or the root. */
export function parentKey(parent: Id | undefined): string {
  return parent === undefined ? "" : parent.key;
}

export function sameId(a: Id | undefined, b: Id | undefined): boolean {
  if (a === undefined || b === undefined) return a === b;
  return a.equals(b);
}

/** Order ids as Rust orders `Option<Id>`: none first, then by their bytes. */
export function compareIds(a: Id | undefined, b: Id | undefined): number {
  if (a === undefined || b === undefined)
    return (a === undefined ? 0 : 1) - (b === undefined ? 0 : 1);
  return Id.compare(a, b);
}

export interface Atom {
  readonly id: Id;
  readonly tag: Tag;
}

export interface Char {
  readonly id: Id;
  readonly ch: string;
  readonly marks: Map<string, Value>;
}

/** A list's items, or a tree's nodes under each parent. */
export class Seq {
  readonly lists = new Map<string, Atom[]>();
  /** Each placed item's lists, one per visible placement. */
  readonly at = new Map<string, (Id | undefined)[]>();
  /** A plain-value list's values, by item. */
  readonly values = new Map<string, Value>();

  list(parent: Id | undefined): readonly Atom[] {
    return this.lists.get(parentKey(parent)) ?? [];
  }

  /** Every visible placement of `id`: its list and index. */
  places(id: Id): [Id | undefined, number][] {
    // `sort` puts `undefined` (the root) last without asking the comparator; Rust orders it first.
    const parents = (this.at.get(id.key) ?? [])
      .map((parent) => ({ parent }))
      .sort((a, b) => compareIds(a.parent, b.parent))
      .map(({ parent }) => parent);
    const out: [Id | undefined, number][] = [];
    let last: Id | undefined | null = null;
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
  parent(id: Id): { readonly parent: Id | undefined } | undefined {
    const parents = this.at.get(id.key);
    return parents?.length === 1 ? { parent: parents[0] } : undefined;
  }

  clone(): Seq {
    const out = new Seq();
    for (const [key, list] of this.lists) out.lists.set(key, [...list]);
    for (const [key, parents] of this.at) out.at.set(key, [...parents]);
    for (const [key, value] of this.values) out.values.set(key, value);
    return out;
  }
}

/** A set's member: its Convex index key, which orders and identifies it, and its value. */
export interface Member {
  readonly key: Uint8Array;
  readonly value: Value;
}

export type Container =
  | { readonly kind: "text"; chars: Char[] }
  | { readonly kind: "seq"; readonly seq: Seq }
  | { readonly kind: "map"; readonly fields: Map<string, Value> }
  | { readonly kind: "set"; readonly members: Map<string, Member> }
  | { readonly kind: "count"; value: number }
  /** `undefined` until assigned: a map renders a nested cell's key only once it is. */
  | { readonly kind: "cell"; value: Value | undefined };

function fresh(kind: Kind): Container | undefined {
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
      return { kind: "cell", value: undefined };
    case "value":
      return undefined;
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

const mismatch = (what: string, path: Path): never => {
  throw new EmbeddedInvariantError(
    `sequence: an op's expected id does not hold (${what} at ${pathKey(path)})`,
  );
};

export class State implements Base {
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
    const container = fresh(kind);
    if (container === undefined) return;
    this.boxes.set(pathKey(path), container);
    if (kind.kind === "map")
      for (const [key, nested] of kind.fields) this.#create(child(path, { key }), nested);
  }

  get(path: Path): Container | undefined {
    return this.boxes.get(pathKey(path));
  }

  /** A plain-value list item's value, its path the list's then the item's. */
  plain(path: Path): Value | undefined {
    const last = path.at(-1);
    if (last === undefined || "key" in last) return undefined;
    const container = this.get(path.slice(0, -1));
    return container?.kind === "seq" ? container.seq.values.get(last.item.key) : undefined;
  }

  text(path: Path): readonly Char[] {
    const container = this.get(path);
    return container?.kind === "text" ? container.chars : [];
  }

  chars(path: Path): readonly Char[] {
    return this.text(path);
  }

  count(path: Path): number {
    const container = this.get(path);
    return container?.kind === "count" ? container.value : 0;
  }

  cell(path: Path): Value | undefined {
    const container = this.get(path);
    return container?.kind === "cell" ? container.value : undefined;
  }

  set(path: Path): readonly Member[] {
    const container = this.get(path);
    return container?.kind === "set" ? [...container.members.values()] : [];
  }

  map(path: Path): ReadonlyMap<string, Value> {
    const container = this.get(path);
    return container?.kind === "map" ? container.fields : new Map();
  }

  each(path: Path, parent: Id | undefined, visit: (item: Id) => void): void {
    for (const atom of this.seq(path)?.list(parent) ?? []) visit(atom.id);
  }

  item(path: Path, item: Id): Value | undefined {
    return this.seq(path)?.values.get(item.key);
  }

  same(): boolean {
    return false;
  }

  sameItem(): boolean {
    return false;
  }

  seq(path: Path): Seq | undefined {
    const container = this.get(path);
    return container?.kind === "seq" ? container.seq : undefined;
  }

  /** The visible length of a text, or of one list of a list or tree. */
  len(path: Path, parent: Id | undefined): number {
    const container = this.get(path);
    if (container?.kind === "text") return container.chars.length;
    if (container?.kind === "seq") return container.seq.list(parent).length;
    return 0;
  }

  /** The id at visible rank `rank` of a text or of one list. */
  id(path: Path, parent: Id | undefined, rank: number): Id | undefined {
    const container = this.get(path);
    if (container?.kind === "text") return container.chars[rank]?.id;
    if (container?.kind === "seq") return container.seq.list(parent)[rank]?.id;
    return undefined;
  }

  /** The id left of rank `rank`, as an insert there expects it. */
  left(path: Path, parent: Id | undefined, rank: number): Id | undefined {
    return rank === 0 ? undefined : this.id(path, parent, rank - 1);
  }

  /** Apply a canonical op, its expected ids checked first. */
  apply(canon: Canon, tag: Tag): void {
    const path = canon.path;
    const container = this.boxes.get(pathKey(path));
    if (container === undefined)
      throw new EmbeddedInvariantError(`sequence: no container at ${pathKey(path)}`);
    const kind = Schema.at(this.kind, path);
    const tree = kind?.kind === "tree";
    const plain = Schema.plain(kind);
    const op = canon.op;
    const created: [Id, Value][] = [];
    const retract: Id[] = [];
    if (op.kind === "insert" && container.kind === "text") {
      const chars = container.chars;
      const at = op.rank;
      if (at > chars.length || !sameId(op.left, at === 0 ? undefined : chars[at - 1]?.id))
        return mismatch("insert", path);
      const added: Char[] = Array.from(op.text, (ch, offset) => ({
        id: op.first.add(offset),
        ch,
        marks: new Map(),
      }));
      container.chars = [...chars.slice(0, at), ...added, ...chars.slice(at)];
    } else if (op.kind === "delete" && container.kind === "text") {
      const chars = container.chars;
      if (op.len === 0 || op.rank + op.len > chars.length || !sameId(chars[op.rank]?.id, op.first))
        return mismatch("delete", path);
      chars.splice(op.rank, op.len);
    } else if (op.kind === "mark" && container.kind === "text") {
      const chars = container.chars;
      const end = op.rank + op.len;
      const first = chars[op.rank];
      const last = chars[end - 1];
      if (
        op.len === 0 ||
        end > chars.length ||
        first === undefined ||
        last === undefined ||
        !sameId(first.id, op.first) ||
        !sameId(last.id, op.last)
      )
        return mismatch("mark", path);
      // A clone shares its chars; a mark writes fresh ones.
      for (let at = op.rank; at < end; at++) {
        const held = chars[at];
        if (held === undefined) continue;
        const marks = new Map(held.marks);
        if (op.value === undefined) marks.delete(op.key);
        else marks.set(op.key, op.value);
        chars[at] = { id: held.id, ch: held.ch, marks };
      }
    } else if (op.kind === "place" && container.kind === "seq") {
      const seq = container.seq;
      const key = parentKey(op.parent);
      const list = seq.lists.get(key) ?? [];
      const at = op.rank;
      if (at > list.length || !sameId(op.left, at === 0 ? undefined : list[at - 1]?.id))
        return mismatch("place", path);
      seq.lists.set(key, [
        ...list.slice(0, at),
        ...op.items.map(([id]): Atom => ({ id, tag })),
        ...list.slice(at),
      ]);
      for (const [id, value] of op.items) {
        const held = seq.at.get(id.key);
        if (held === undefined) seq.at.set(id.key, [op.parent]);
        else held.push(op.parent);
        if (value === undefined) continue;
        if (plain) seq.values.set(id.key, value);
        else created.push([id, value]);
      }
    } else if (op.kind === "unplace" && container.kind === "seq") {
      const seq = container.seq;
      const key = parentKey(op.parent);
      const list = seq.lists.get(key) ?? [];
      seq.lists.set(key, list);
      if (op.len === 0 || op.rank + op.len > list.length || !sameId(list[op.rank]?.id, op.first))
        return mismatch("unplace", path);
      const gone = list.splice(op.rank, op.len).map((atom) => atom.id);
      for (const id of gone) {
        const parents = seq.at.get(id.key);
        if (parents !== undefined) {
          const index = parents.findIndex((held) => sameId(held, op.parent));
          if (index >= 0) parents.splice(index, 1);
          if (parents.length === 0) seq.at.delete(id.key);
        }
        if (op.retract) retract.push(id);
      }
      if (tree) {
        // The forest may hold a cycle the cycle law has not reverted yet.
        const seen = new Set(retract.map((id) => id.key));
        for (let at = 0; at < retract.length; at++)
          for (const atom of seq.list(retract[at]))
            if (!seen.has(atom.id.key)) {
              seen.add(atom.id.key);
              retract.push(atom.id);
            }
      }
    } else if (op.kind === "assign" && container.kind === "map") {
      container.fields.set(op.key, op.value);
    } else if (op.kind === "unset" && container.kind === "map") {
      container.fields.delete(op.key);
    } else if (op.kind === "add" && container.kind === "set") {
      const key = Key.of(op.value);
      container.members.set(Key.text(op.value), { key, value: op.value });
    } else if (op.kind === "remove" && container.kind === "set") {
      container.members.delete(Key.text(op.value));
    } else if (op.kind === "count" && container.kind === "count") {
      container.value = op.value;
    } else if (op.kind === "cell" && container.kind === "cell") {
      container.value = op.value;
    } else if (op.kind === "clear" && container.kind === "cell") {
      container.value = undefined;
    } else throw new EmbeddedInvariantError(`sequence: an op of another kind at ${pathKey(path)}`);
    for (const id of retract) this.retracted.add(id.key);
    if (created.length > 0) {
      const item = kind === undefined ? undefined : Schema.item(kind);
      if (item === undefined)
        throw new EmbeddedInvariantError("sequence: items placed outside a list");
      for (const [id, value] of created) {
        const at = child(path, { item: id });
        this.#create(at, item);
        const fields = this.get(at);
        const plainFields = Values.object(value);
        if (fields?.kind === "map" && plainFields !== undefined)
          for (const [key, held] of Values.entries(plainFields)) fields.fields.set(key, held);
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
        key,
        to,
        value,
      }));
      return { marks, text };
    }
    if (container.kind === "seq") {
      const seq = container.seq;
      if (Schema.plain(kind))
        return seq.list(undefined).map((atom) => seq.values.get(atom.id.key) ?? null);
      if (kind.kind === "list") return seq.list(undefined).map((atom) => this.#item(path, atom.id));
      return this.#nodes(path, seq, undefined, new Set());
    }
    if (container.kind === "map" && kind.kind === "map") {
      const out: { [key: string]: Value } = {};
      for (const [key, value] of container.fields) out[key] = value;
      for (const [key] of kind.fields) {
        const at = child(path, { key });
        const nested = this.get(at);
        if (nested?.kind !== "cell" || nested.value !== undefined) out[key] = this.render(at);
      }
      return out;
    }
    if (container.kind === "set")
      return [...container.members.values()]
        .sort((a, b) => Values.bytes(a.key, b.key))
        .map((member) => member.value);
    if (container.kind === "count") return container.value;
    if (container.kind === "cell") return container.value ?? null;
    return null;
  }

  #item(path: Path, id: Id): Value {
    const value = this.render(child(path, { item: id }));
    return { ...Values.object(value), _id: id.text };
  }

  #nodes(path: Path, seq: Seq, parent: Id | undefined, seen: Set<string>): Value[] {
    const out: Value[] = [];
    for (const atom of seq.list(parent)) {
      if (seen.has(atom.id.key)) continue;
      seen.add(atom.id.key);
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
  for (const key of [...keys].sort(Values.compare)) {
    let open: { readonly from: number; readonly value: Value } | undefined;
    chars.forEach((char, at) => {
      const here = char.marks.get(key);
      if (open !== undefined && here !== undefined && Values.equal(open.value, here)) return;
      if (open !== undefined) runs.push([open.from, at, key, open.value]);
      open = here === undefined ? undefined : { from: at, value: here };
    });
    const last: { readonly from: number; readonly value: Value } | undefined = open;
    if (last !== undefined) runs.push([last.from, chars.length, key, last.value]);
  }
  runs.sort((a, b) => a[0] - b[0] || Values.compare(a[2], b[2]));
  return runs;
}
