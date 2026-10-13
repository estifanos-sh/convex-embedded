/**
 * The visible digest (protocol §2.5): what renders, with its identities, hashed history-
 * independently. Its grammar frames integers fixed-width and big-endian and a variable part as
 * `lp(x) = u32be(len) ‖ x`; each hash is `H(domain, bytes)` under a registered `visible/*` domain.
 * A container's leaves, keyed and ordered by its kind's rule, close a content-defined page after an
 * item whose key's level exceeds the page's, pages of pages up to the first level that closes
 * none, and the container's root is over that tree (or its slot). A nested container is its
 * parent's slot by its root, so a field has one root. `Pager` computes a whole state's root; a text
 * field's store keeps its tree paged (`text/pages.ts`), hashed by the same primitives.
 * `crates/sequence/src/digest.rs` computes the same bytes.
 */
import type { Value } from "convex/values";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { Id } from "./id";
import { child, type Path } from "./op";
import { Schema } from "./schema";
import { type Char, markRuns, type State } from "./state";
import { Runs, Run } from "./text/visible";
import { Values } from "./values";

const LEVEL_CAP = 51;

/** The role tag of a text's leaves and of a rich text's marks. */
export const TEXT = 0x01;
const MARK = 0x0a;

/** A leaf's or a page's bytes, framed as the grammar frames them. */
export class Grammar {
  readonly #bytes: number[] = [];

  get bytes(): Uint8Array {
    return Uint8Array.from(this.#bytes);
  }

  byte(value: number): this {
    this.#bytes.push(value);
    return this;
  }

  u16(value: number): this {
    this.#bytes.push((value >>> 8) & 0xff, value & 0xff);
    return this;
  }

  u32(value: number): this {
    this.#bytes.push(
      (value >>> 24) & 0xff,
      (value >>> 16) & 0xff,
      (value >>> 8) & 0xff,
      value & 0xff,
    );
    return this;
  }

  raw(bytes: Uint8Array): this {
    for (const byte of bytes) this.#bytes.push(byte);
    return this;
  }

  /** `lp(x) = u32be(len) ‖ x`. */
  lp(bytes: Uint8Array): this {
    return this.u32(bytes.length).raw(bytes);
  }

  id(id: Id): this {
    return this.raw(id.bytes);
  }

  /** `opt(x)`: `0x00`, or `0x01 ‖ x`. */
  optId(id: Id | undefined): this {
    return id === undefined ? this.byte(0) : this.byte(1).id(id);
  }

  /** `val(v)`. */
  value(value: Value): this {
    return this.raw(Values.digest(value));
  }
}

export class Digest {
  /** `H(leaf, leaf bytes)`. */
  static leaf(bytes: Uint8Array): Uint8Array {
    return new Hasher(Domain.VISIBLE_LEAF).fixed(bytes).finish();
  }

  /** `⌊clz256(H(level, key))/5⌋`, capped at 51: the content-defined boundary a key makes. */
  static level(key: Uint8Array): number {
    const hash = new Hasher(Domain.VISIBLE_LEVEL).fixed(key).finish();
    let zeros = 0;
    for (const byte of hash) {
      if (byte === 0) zeros += 8;
      else {
        zeros += Math.clz32(byte) - 24;
        break;
      }
    }
    return Math.min(Math.floor(zeros / 5), LEVEL_CAP);
  }

  /** `H(page, u8(level) ‖ u32be(count) ‖ child digests)`. */
  static page(level: number, digests: readonly Uint8Array[]): Uint8Array {
    const bytes = new Grammar().byte(level).u32(digests.length);
    for (const digest of digests) bytes.raw(digest);
    return new Hasher(Domain.VISIBLE_PAGE).fixed(bytes.bytes).finish();
  }

  /** `tree(L) = H(tree, u8(top) ‖ digest(top))`, `tree(∅) = H(tree, 0xFF)`. */
  static tree(top: { readonly id: Uint8Array; readonly level: number } | undefined): Uint8Array {
    const bytes =
      top === undefined ? new Grammar().byte(0xff) : new Grammar().byte(top.level).raw(top.id);
    return new Hasher(Domain.VISIBLE_TREE).fixed(bytes.bytes).finish();
  }

  /** `H(root, parts)`: `kind ‖ tree`, `0x02 ‖ tree(text) ‖ tree(marks)`, or `kind ‖ slot`. */
  static root(parts: Grammar): Uint8Array {
    return new Hasher(Domain.VISIBLE_ROOT).fixed(parts.bytes).finish();
  }

  /** A text field's root over the tree whose top is `top`. */
  static text(top: { readonly id: Uint8Array; readonly level: number } | undefined): Uint8Array {
    return Digest.root(new Grammar().byte(TEXT).raw(Digest.tree(top)));
  }
}

interface Item {
  readonly digest: Uint8Array;
  readonly lvl: number;
  readonly size: number;
}

/** A built page: its digest in hex, and the bytes a store would keep for it. */
export type Built = readonly [string, number];

/** A whole state's root, every page built from scratch. */
export class Pager {
  constructor(
    /** Every page built, when the caller counts them. */
    readonly pages?: Built[],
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
    this.pages?.push([Hex.encode(digest), size]);
    return { digest, lvl: items.at(-1)?.lvl ?? 0, size };
  }

  /** `tree(L)`: pages closing after an item whose key's level exceeds the page's, up a level. */
  #tree(leaves: readonly (readonly [Uint8Array, Uint8Array])[]): Uint8Array {
    if (leaves.length === 0) return Digest.tree(undefined);
    let items: Item[] = leaves.map(([name, leaf]) => ({
      digest: Digest.leaf(leaf),
      lvl: Digest.level(name),
      size: leaf.length,
    }));
    for (let at = 0; ; at++) {
      const made: Item[] = [];
      let open: Item[] = [];
      let closed = 0;
      for (const item of items) {
        open.push(item);
        if (item.lvl > at) {
          made.push(this.#page(at, open));
          open = [];
          closed++;
        }
      }
      if (closed === 0) return Digest.tree({ id: this.#page(at, open).digest, level: at });
      if (open.length > 0) made.push(this.#page(at, open));
      items = made;
    }
  }

  /** `slot = 0x00 ‖ val(v) | 0x01 ‖ kind ‖ root(c)`. */
  #slot(state: State, path: Path, out: Grammar): void {
    const kind = Schema.at(state.kind, path);
    if (kind === undefined || kind.kind === "value") out.byte(0).value(state.plain(path) ?? null);
    else out.byte(1).byte(Schema.tag(kind)).raw(this.#container(state, path));
  }

  #container(state: State, path: Path): Uint8Array {
    const kind = Schema.at(state.kind, path);
    const container = state.get(path);
    if (kind === undefined || container === undefined) return new Uint8Array(32);
    const tag = Schema.tag(kind);
    const root = (tree: Uint8Array) => Digest.root(new Grammar().byte(tag).raw(tree));
    if (container.kind === "text") {
      const text = this.#tree(textLeaves(container.chars));
      if (kind.kind === "text") return root(text);
      const marks = this.#tree(markLeaves(container.chars));
      return Digest.root(new Grammar().byte(tag).raw(text).raw(marks));
    }
    if (container.kind === "seq" && kind.kind === "list") {
      const leaves: [Uint8Array, Uint8Array][] = [];
      for (const atom of container.seq.list(undefined)) {
        const leaf = new Grammar().byte(0x03).id(atom.id);
        this.#slot(state, child(path, { item: atom.id }), leaf);
        leaves.push([atom.id.bytes, leaf.bytes]);
      }
      return root(this.#tree(leaves));
    }
    if (container.kind === "seq" && kind.kind === "tree") {
      const seq = container.seq;
      const leaves: [Uint8Array, Uint8Array][] = [];
      const stack: [Id | undefined, number][] = [[undefined, 0]];
      const seen = new Set<string>();
      for (;;) {
        const top = stack.pop();
        if (top === undefined) break;
        const [parent, index] = top;
        const atom = seq.list(parent)[index];
        if (atom === undefined) continue;
        stack.push([parent, index + 1]);
        if (seen.has(atom.id.key)) continue;
        seen.add(atom.id.key);
        const leaf = new Grammar().byte(0x04).id(atom.id).optId(parent);
        this.#slot(state, child(path, { item: atom.id }), leaf);
        leaves.push([atom.id.bytes, leaf.bytes]);
        stack.push([atom.id, 0]);
      }
      return root(this.#tree(leaves));
    }
    if (container.kind === "map" && kind.kind === "map") {
      // Ordered by the key's own UTF-8 bytes: `lp(key)` is framing, not order.
      const entries: [Uint8Array, Uint8Array][] = [];
      for (const [key, value] of container.fields) {
        const name = Values.utf8(key);
        entries.push([name, new Grammar().byte(0x05).lp(name).byte(0).value(value).bytes]);
      }
      for (const [key] of kind.fields) {
        const name = Values.utf8(key);
        const leaf = new Grammar().byte(0x05).lp(name);
        this.#slot(state, child(path, { key }), leaf);
        entries.push([name, leaf.bytes]);
      }
      entries.sort((a, b) => Values.bytes(a[0], b[0]));
      // Keyed `lp(key)`, ordered by the key alone.
      return root(
        this.#tree(entries.map(([name, leaf]) => [new Grammar().lp(name).bytes, leaf] as const)),
      );
    }
    if (container.kind === "set") {
      const members = [...container.members.values()].sort((a, b) => Values.bytes(a.key, b.key));
      return root(
        this.#tree(
          members.map((member) => [
            member.key,
            new Grammar().byte(0x06).lp(member.key).value(member.value).bytes,
          ]),
        ),
      );
    }
    if (container.kind === "count")
      return Digest.root(new Grammar().byte(tag).byte(0).value(container.value));
    if (container.kind === "cell")
      return Digest.root(new Grammar().byte(tag).byte(0).value(container.value));
    return new Uint8Array(32);
  }
}

/** A text's leaves: maximal id-consecutive runs cut at clocks that are multiples of 256. */
function textLeaves(chars: readonly Char[]): [Uint8Array, Uint8Array][] {
  const runs: Run[] = [];
  let last: Id | undefined;
  for (const char of chars) {
    const run = runs.at(-1);
    if (run !== undefined && last?.precedes(char.id)) run.text += char.ch;
    else runs.push(new Run(char.id, char.ch));
    last = char.id;
  }
  return Runs.leaves(runs).map((run) => [run.first.bytes, run.leaf]);
}

/**
 * A rich text's mark leaves, `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)`, keyed
 * `scalar(first) ‖ lp(key)` and ordered by (rank, key).
 */
function markLeaves(chars: readonly Char[]): [Uint8Array, Uint8Array][] {
  return markRuns(chars).map(([from, to, key, value]) => {
    const first = chars[from]?.id;
    const last = chars[to - 1]?.id;
    if (first === undefined || last === undefined) return [new Uint8Array(), new Uint8Array()];
    const name = Values.utf8(key);
    return [
      new Grammar().id(first).lp(name).bytes,
      new Grammar().byte(MARK).id(first).id(last).lp(name).value(value).bytes,
    ];
  });
}
