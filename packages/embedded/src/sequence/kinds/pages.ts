/**
 * The visible digest (protocol §2.5) of every kind: each container's leaves, keyed and ordered by
 * its kind's rule, grouped into content-defined pages hashed to one tree, and the container's root
 * over its tree (or its slot). A nested container is its parent's slot by its root, so a field has
 * one root. `crates/sequence/src/pages.rs` computes the same bytes.
 */
import { Hash, type Scalar } from "../proto/id";
import { Digest, Run } from "../proto/visible";
import { child, type Path } from "./op";
import { Schema } from "./schema";
import { type Char, markRuns, type State } from "./state";
import { Bytes, compareBytes, Values } from "./value";

interface Item {
  readonly digest: Uint8Array;
  readonly lvl: number;
  readonly size: number;
}

/** A page's id (hex) and the bytes a store would keep for it. */
export type Page = readonly [string, number];

const encoder = new TextEncoder();

function key(bytes: Uint8Array): string {
  let out = "";
  for (const byte of bytes) out += byte.toString(16).padStart(2, "0");
  return out;
}

export class Pager {
  constructor(
    /** Every page built, when the caller counts them. */
    readonly pages?: Page[],
  ) {}

  static counting(): Pager {
    return new Pager([]);
  }

  /** The field's root. */
  root(state: State): Uint8Array {
    return this.#container(state, []);
  }

  #page(level: number, items: readonly Item[]): Item {
    const digest = Digest.page(
      level,
      items.map((item) => item.digest),
    );
    const size =
      5 + (level === 0 ? items.reduce((sum, item) => sum + item.size, 0) : items.length * 37);
    this.pages?.push([key(digest), size]);
    return { digest, lvl: items.at(-1)?.lvl ?? 0, size };
  }

  /** `tree(L)`: pages closing after an item whose key's level exceeds the page's, up a level. */
  #tree(leaves: readonly (readonly [Uint8Array, Uint8Array])[]): Uint8Array {
    if (leaves.length === 0) return Hash.of("tree", new Uint8Array([0xff]));
    let items: Item[] = leaves.map(([name, leaf]) => ({
      digest: Hash.of("leaf", leaf),
      lvl: Digest.level(name),
      size: leaf.length,
    }));
    for (let at = 0; ; at++) {
      const pages: Item[] = [];
      let open: Item[] = [];
      let closed = 0;
      for (const item of items) {
        open.push(item);
        if (item.lvl > at) {
          pages.push(this.#page(at, open));
          open = [];
          closed++;
        }
      }
      if (closed === 0) {
        const top = this.#page(at, open);
        return Hash.of("tree", new Uint8Array([at]), top.digest);
      }
      if (open.length > 0) pages.push(this.#page(at, open));
      items = pages;
    }
  }

  /** `slot = 0x00 ‖ val(v) | 0x01 ‖ kind ‖ root(c)`. */
  #slot(state: State, path: Path, out: Bytes): void {
    const kind = Schema.at(state.kind, path);
    out.u8(1);
    out.u8(kind === undefined ? 0 : Schema.tag(kind));
    out.raw(this.#container(state, path));
  }

  #container(state: State, path: Path): Uint8Array {
    const kind = Schema.at(state.kind, path);
    const container = state.get(path);
    if (kind === undefined || container === undefined) return new Uint8Array(32);
    const tag = new Uint8Array([Schema.tag(kind)]);
    const root = (tree: Uint8Array): Uint8Array => Hash.of("root", tag, tree);
    if (container.kind === "text") {
      const text = this.#tree(textLeaves(container.chars));
      if (kind.kind === "text") return root(text);
      const marks = this.#tree(markLeaves(container.chars));
      return Hash.of("root", tag, text, marks);
    }
    if (container.kind === "seq" && kind.kind === "list") {
      const leaves: [Uint8Array, Uint8Array][] = [];
      for (const atom of container.seq.list(undefined)) {
        const leaf = new Bytes();
        leaf.u8(0x03);
        leaf.id(atom.id);
        this.#slot(state, child(path, { item: atom.id }), leaf);
        leaves.push([atom.id.bytes, leaf.finish()]);
      }
      return root(this.#tree(leaves));
    }
    if (container.kind === "seq") {
      const seq = container.seq;
      const leaves: [Uint8Array, Uint8Array][] = [];
      const stack: [Scalar | undefined, number][] = [[undefined, 0]];
      const seen = new Set<string>();
      for (;;) {
        const top = stack.pop();
        if (top === undefined) break;
        const [parent, index] = top;
        const atom = seq.list(parent)[index];
        if (atom === undefined) continue;
        stack.push([parent, index + 1]);
        const name = key(atom.id.bytes);
        if (seen.has(name)) continue;
        seen.add(name);
        const leaf = new Bytes();
        leaf.u8(0x04);
        leaf.id(atom.id);
        leaf.optId(parent);
        this.#slot(state, child(path, { item: atom.id }), leaf);
        leaves.push([atom.id.bytes, leaf.finish()]);
        stack.push([atom.id, 0]);
      }
      return root(this.#tree(leaves));
    }
    if (container.kind === "map" && kind.kind === "map") {
      const entries: [Uint8Array, Uint8Array][] = [];
      for (const [name, value] of container.fields) {
        const lp = Hash.lp(encoder.encode(name));
        const leaf = new Bytes();
        leaf.u8(0x05);
        leaf.raw(lp);
        leaf.u8(0);
        leaf.raw(Values.digest(value));
        entries.push([lp, leaf.finish()]);
      }
      for (const [name] of kind.fields) {
        const lp = Hash.lp(encoder.encode(name));
        const leaf = new Bytes();
        leaf.u8(0x05);
        leaf.raw(lp);
        this.#slot(state, child(path, { key: name }), leaf);
        entries.push([lp, leaf.finish()]);
      }
      entries.sort((a, b) => compareBytes(a[0], b[0]));
      return root(this.#tree(entries));
    }
    if (container.kind === "set") {
      const members = [...container.members.values()].sort((a, b) =>
        compareBytes(a.bytes, b.bytes),
      );
      return root(
        this.#tree(
          members.map((member) => {
            const leaf = new Bytes();
            leaf.u8(0x06);
            leaf.lp(member.bytes);
            leaf.raw(Values.digest(member.value));
            return [member.bytes, leaf.finish()] as const;
          }),
        ),
      );
    }
    if (container.kind === "count")
      return Hash.of("root", new Uint8Array([Schema.tag(kind), 0]), Values.digest(container.value));
    if (container.kind === "cell")
      return Hash.of("root", new Uint8Array([Schema.tag(kind), 0]), Values.digest(container.value));
    return new Uint8Array(32);
  }
}

/** A text's leaves: maximal id-consecutive runs cut at clocks that are multiples of 256. */
function textLeaves(chars: readonly Char[]): [Uint8Array, Uint8Array][] {
  const runs: { first: Scalar; text: string[] }[] = [];
  let last: Scalar | undefined;
  for (const char of chars) {
    const run = runs.at(-1);
    if (run !== undefined && last !== undefined && last.precedes(char.id)) run.text.push(char.ch);
    else runs.push({ first: char.id, text: [char.ch] });
    last = char.id;
  }
  const leaves: Run[] = [];
  for (const run of runs) Digest.cut(new Run(run.first, run.text.join("")), leaves);
  return leaves.map((run) => {
    const leaf = new Bytes();
    leaf.u8(0x01);
    leaf.id(run.first);
    const len = Array.from(run.text).length;
    leaf.u8(len >> 8);
    leaf.u8(len & 0xff);
    leaf.str(run.text);
    return [run.first.bytes, leaf.finish()];
  });
}

/** A rich text's mark leaves, keyed `scalar(first) ‖ lp(key)` and ordered by (rank, key). */
function markLeaves(chars: readonly Char[]): [Uint8Array, Uint8Array][] {
  return markRuns(chars).map(([from, to, name, value]) => {
    const first = (chars[from] as Char).id;
    const last = (chars[to - 1] as Char).id;
    const named = new Bytes();
    named.id(first);
    named.str(name);
    const leaf = new Bytes();
    leaf.u8(0x0a);
    leaf.id(first);
    leaf.id(last);
    leaf.str(name);
    leaf.raw(Values.digest(value));
    return [named.finish(), leaf.finish()];
  });
}
