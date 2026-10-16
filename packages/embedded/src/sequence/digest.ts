/**
 * The visible digest (protocol §2.5): what renders, with its identities, hashed history-
 * independently. Its grammar frames integers fixed-width and big-endian and a variable part as
 * `lp(x) = u32be(len) ‖ x`; each hash is `H(domain, bytes)` under a registered `visible/*` domain.
 * A container's leaves, keyed and ordered by its kind's rule, close a content-defined page after an
 * item whose key's level exceeds the page's, pages of pages up to the first level that closes
 * none, and the container's root is over that tree (or its slot). A nested container is its
 * parent's slot by its root, so a field has one root. `Pager` computes a whole state's root.
 * `crates/sequence/src/digest.rs` computes the same bytes.
 */
import type { Value } from "convex/values";

import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";
import type { Id } from "./id";
import { child, type Path, pathKey } from "./op";
import { Schema } from "./schema";
import { type Char, markRuns, type State } from "./state";
import { Runs, Run } from "./text/visible";
import { Values } from "./values";

const LEVEL_CAP = 51;

/** The role tag of a text's leaves and of a rich text's marks. */
export const TEXT = 0x01;
export const RICH = 0x02;
export const MARK = 0x0a;

/** A leaf's or a page's bytes, framed as the grammar frames them. */
export class Grammar {
  #buffer: Uint8Array;
  #at = 0;

  constructor(capacity = 64) {
    this.#buffer = new Uint8Array(capacity);
  }

  get bytes(): Uint8Array {
    return this.#buffer.slice(0, this.#at);
  }

  #room(bytes: number): Uint8Array {
    const needed = this.#at + bytes;
    if (needed > this.#buffer.length) {
      const grown = new Uint8Array(Math.max(needed, this.#buffer.length * 2));
      grown.set(this.#buffer.subarray(0, this.#at));
      this.#buffer = grown;
    }
    return this.#buffer;
  }

  byte(value: number): this {
    this.#room(1)[this.#at++] = value;
    return this;
  }

  u16(value: number): this {
    const buffer = this.#room(2);
    buffer[this.#at++] = (value >>> 8) & 0xff;
    buffer[this.#at++] = value & 0xff;
    return this;
  }

  u32(value: number): this {
    const buffer = this.#room(4);
    buffer[this.#at++] = (value >>> 24) & 0xff;
    buffer[this.#at++] = (value >>> 16) & 0xff;
    buffer[this.#at++] = (value >>> 8) & 0xff;
    buffer[this.#at++] = value & 0xff;
    return this;
  }

  raw(bytes: Uint8Array): this {
    this.#room(bytes.length).set(bytes, this.#at);
    this.#at += bytes.length;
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

/** `domain`'s hash: `hasher` started again when one is handed, else a new one. */
const start = (domain: Domain, hasher: Hasher | undefined): Hasher =>
  hasher === undefined ? new Hasher(domain) : hasher.reset(domain);

export class Digest {
  /** `H(leaf, leaf bytes)`, in `hasher` when one is handed. */
  static leaf(bytes: Uint8Array, hasher?: Hasher): Uint8Array {
    return start(Domain.VISIBLE_LEAF, hasher).fixed(bytes).finish();
  }

  /** `⌊clz256(H(level, key))/5⌋`, capped at 51: the content-defined boundary a key makes. */
  static level(key: Uint8Array, hasher?: Hasher): number {
    return Digest.#level(start(Domain.VISIBLE_LEVEL, hasher).fixed(key).finish());
  }

  /**
   * The level of a leaf that weighs `bytes` in a tree whose pages close about every `budget`
   * bytes: its key's `level`, and at least 1 when `u32be(H(level, key)[28..32]) / 2^32` falls below
   * `bytes / budget`, so a page closes after a heavy leaf as often as it holds `budget` bytes.
   */
  static sized(key: Uint8Array, bytes: number, budget: number, hasher?: Hasher): number {
    const hash = start(Domain.VISIBLE_LEVEL, hasher).fixed(key).finish();
    const level = Digest.#level(hash);
    if (level > 0) return level;
    const tail =
      (hash[28] as number) * 0x100_0000 +
      (hash[29] as number) * 0x1_0000 +
      (hash[30] as number) * 0x100 +
      (hash[31] as number);
    return tail * budget < bytes * 0x1_0000_0000 ? 1 : 0;
  }

  static #level(this: void, hash: Uint8Array): number {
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

  /** `H(page, u8(level) ‖ u32be(count) ‖ child digests)`, in `hasher` when one is handed. */
  static page(level: number, digests: readonly Uint8Array[], hasher?: Hasher): Uint8Array {
    const count = digests.length;
    const head = Uint8Array.of(
      level,
      count >>> 24,
      (count >>> 16) & 0xff,
      (count >>> 8) & 0xff,
      count & 0xff,
    );
    const out = start(Domain.VISIBLE_PAGE, hasher).fixed(head);
    for (const digest of digests) out.fixed(digest);
    return out.finish();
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

/**
 * One leaf of a container's tree as `#tree` takes it: its memo key, the values its bytes are a
 * function of (a value, a nested container's root, a parent's key), its name and its bytes.
 */
type Slot = { readonly value: Value } | { readonly tag: number; readonly root: Uint8Array };

interface Leaf {
  readonly key: string;
  readonly inputs: readonly unknown[];
  readonly name: () => Uint8Array;
  readonly bytes: () => Uint8Array;
}

/** What a container's tree last hashed: each leaf by its key, and each level's pages. */
interface Memo {
  leaves: Map<string, { readonly inputs: readonly unknown[]; readonly item: Item }>;
  pages: Map<Uint8Array, { readonly children: readonly Uint8Array[]; readonly item: Item }>[];
}

/**
 * A state's root. A pager remembers what it hashed: each container's root, and in each tree the
 * digest of every leaf by the values its bytes are a function of and of every page by its
 * children's digests. So a pager kept beside one state while canonical ops are applied to it, told
 * the paths they touched, rehashes only the containers on those paths, and in them only the leaves
 * whose values changed and the pages over them: the pages an entry touches, as a text's stored tree
 * rewrites only its edit's path.
 */
export class Pager {
  readonly #memos = new Map<string, Memo>();
  readonly #roots = new Map<string, { readonly container: unknown; readonly root: Uint8Array }>();
  /** The containers to hash again: every one, or those on the paths applied since the last root. */
  #dirty: Set<string> | undefined;

  constructor(
    /** Every page built, when the caller counts them. */
    readonly pages?: Built[],
  ) {}

  static counting(): Pager {
    return new Pager([]);
  }

  /**
   * The field's root. `touched`, the paths of the canonical ops applied to `state` since this
   * pager's last root of it, limits the containers hashed again to theirs and their ancestors';
   * absent, every container is visited.
   */
  root(state: State, touched?: readonly Path[]): Uint8Array {
    if (touched === undefined || this.#roots.size === 0) this.#dirty = undefined;
    else {
      const dirty = new Set<string>();
      for (const path of touched)
        for (let at = 0; at <= path.length; at++) dirty.add(pathKey(path.slice(0, at)));
      this.#dirty = dirty;
    }
    return this.#container(state, []);
  }

  #page(memo: Memo, next: Memo["pages"][number], level: number, items: readonly Item[]): Item {
    const children = items.map((item) => item.digest);
    const first = children[0];
    const held = first === undefined ? undefined : memo.pages[level]?.get(first);
    if (
      held !== undefined &&
      held.children.length === children.length &&
      held.children.every((digest, at) => digest === children[at])
    ) {
      if (first !== undefined) next.set(first, held);
      return held.item;
    }
    const digest = Digest.page(level, children);
    const size =
      5 + (level === 0 ? items.reduce((sum, item) => sum + item.size, 0) : items.length * 37);
    this.pages?.push([Hex.encode(digest), size]);
    const item = { digest, lvl: items.at(-1)?.lvl ?? 0, size };
    if (first !== undefined) next.set(first, { children, item });
    return item;
  }

  /** `tree(L)`: pages closing after an item whose key's level exceeds the page's, up a level. */
  #tree(scope: string, leaves: readonly Leaf[]): Uint8Array {
    const memo: Memo = this.#memos.get(scope) ?? { leaves: new Map(), pages: [] };
    this.#memos.set(scope, memo);
    if (leaves.length === 0) {
      memo.leaves = new Map();
      memo.pages = [];
      return Digest.tree(undefined);
    }
    const held: Memo["leaves"] = new Map();
    let items: Item[] = leaves.map((leaf) => {
      const last = memo.leaves.get(leaf.key);
      const item =
        last !== undefined &&
        last.inputs.length === leaf.inputs.length &&
        last.inputs.every((input, at) => Object.is(input, leaf.inputs[at]))
          ? last.item
          : Pager.#leaf(leaf);
      held.set(leaf.key, { inputs: leaf.inputs, item });
      return item;
    });
    memo.leaves = held;
    const pages: Memo["pages"] = [];
    for (let at = 0; ; at++) {
      const next: Memo["pages"][number] = new Map();
      pages.push(next);
      const made: Item[] = [];
      let open: Item[] = [];
      let closed = 0;
      for (const item of items) {
        open.push(item);
        if (item.lvl > at) {
          made.push(this.#page(memo, next, at, open));
          open = [];
          closed++;
        }
      }
      if (closed === 0) {
        const top = this.#page(memo, next, at, open);
        memo.pages = pages;
        return Digest.tree({ id: top.digest, level: at });
      }
      if (open.length > 0) made.push(this.#page(memo, next, at, open));
      items = made;
    }
  }

  static #leaf(this: void, leaf: Leaf): Item {
    const bytes = leaf.bytes();
    return { digest: Digest.leaf(bytes), lvl: Digest.level(leaf.name()), size: bytes.length };
  }

  /** A slot's content: a plain value, or a nested container's root under its kind's tag. */
  #slotOf(state: State, path: Path): Slot {
    const kind = Schema.at(state.kind, path);
    if (kind === undefined || kind.kind === "value") return { value: state.plain(path) ?? null };
    return { tag: Schema.tag(kind), root: this.#container(state, path) };
  }

  /** What a slot's bytes are a function of, as a leaf's memo compares it. */
  static #inputs(this: void, slot: Slot): readonly unknown[] {
    return "value" in slot ? [slot.value] : [slot.tag, slot.root];
  }

  /** `slot = 0x00 ‖ val(v) | 0x01 ‖ kind ‖ root(c)`. */
  static #slot(this: void, slot: Slot, out: Grammar): Grammar {
    if ("value" in slot) return out.byte(0).value(slot.value);
    return out.byte(1).byte(slot.tag).raw(slot.root);
  }

  /**
   * A container's root, hashed again only when it lies on a touched path or is not the container
   * last hashed there (an item's containers made again under its id).
   */
  #container(state: State, path: Path): Uint8Array {
    const scope = pathKey(path);
    const container = state.get(path);
    const held = this.#roots.get(scope);
    if (
      held !== undefined &&
      held.container === container &&
      this.#dirty !== undefined &&
      !this.#dirty.has(scope)
    )
      return held.root;
    const root = this.#hash(state, path, scope);
    this.#roots.set(scope, { container, root });
    return root;
  }

  #hash(state: State, path: Path, scope: string): Uint8Array {
    const kind = Schema.at(state.kind, path);
    const container = state.get(path);
    if (kind === undefined || container === undefined) return new Uint8Array(32);
    const tag = Schema.tag(kind);
    const root = (tree: Uint8Array) => Digest.root(new Grammar().byte(tag).raw(tree));
    if (container.kind === "text") {
      const text = this.#tree(scope, textLeaves(container.chars));
      if (kind.kind === "text") return root(text);
      const marks = this.#tree(`${scope}#marks`, markLeaves(container.chars));
      return Digest.root(new Grammar().byte(tag).raw(text).raw(marks));
    }
    if (container.kind === "seq" && kind.kind === "list") {
      const leaves: Leaf[] = [];
      for (const atom of container.seq.list(undefined)) {
        const slot = this.#slotOf(state, child(path, { item: atom.id }));
        leaves.push({
          key: atom.id.key,
          inputs: Pager.#inputs(slot),
          name: () => atom.id.bytes,
          bytes: () => Pager.#slot(slot, new Grammar().byte(0x03).id(atom.id)).bytes,
        });
      }
      return root(this.#tree(scope, leaves));
    }
    if (container.kind === "seq" && kind.kind === "tree") {
      const seq = container.seq;
      const leaves: Leaf[] = [];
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
        const slot = this.#slotOf(state, child(path, { item: atom.id }));
        leaves.push({
          key: atom.id.key,
          inputs: [parent?.key, ...Pager.#inputs(slot)],
          name: () => atom.id.bytes,
          bytes: () => Pager.#slot(slot, new Grammar().byte(0x04).id(atom.id).optId(parent)).bytes,
        });
        stack.push([atom.id, 0]);
      }
      return root(this.#tree(scope, leaves));
    }
    if (container.kind === "map" && kind.kind === "map") {
      // Ordered by the key's own UTF-8 bytes, keyed `lp(key)`: `lp` is framing, not order.
      const entries: [Uint8Array, Leaf][] = [];
      const leaf = (key: string, slot: Slot): void => {
        const name = Values.utf8(key);
        entries.push([
          name,
          {
            key,
            inputs: Pager.#inputs(slot),
            name: () => new Grammar().lp(name).bytes,
            bytes: () => Pager.#slot(slot, new Grammar().byte(0x05).lp(name)).bytes,
          },
        ]);
      };
      for (const [key, value] of container.fields) leaf(key, { value });
      for (const [key] of kind.fields) leaf(key, this.#slotOf(state, child(path, { key })));
      entries.sort((a, b) => Values.bytes(a[0], b[0]));
      return root(
        this.#tree(
          scope,
          entries.map(([, held]) => held),
        ),
      );
    }
    if (container.kind === "set") {
      const members = [...container.members].sort((a, b) => Values.bytes(a[1].key, b[1].key));
      return root(
        this.#tree(
          scope,
          members.map(([key, member]) => ({
            key,
            inputs: [member],
            name: () => member.key,
            bytes: () => new Grammar().byte(0x06).lp(member.key).value(member.value).bytes,
          })),
        ),
      );
    }
    if (container.kind === "count")
      return Digest.root(new Grammar().byte(tag).byte(0).value(container.value));
    if (container.kind === "cell" && container.value !== undefined)
      return Digest.root(new Grammar().byte(tag).byte(0).value(container.value));
    return new Uint8Array(32);
  }
}

/** A text's leaves: maximal id-consecutive runs cut at clocks that are multiples of 256. */
function textLeaves(chars: readonly Char[]): Leaf[] {
  const runs: Run[] = [];
  let last: Id | undefined;
  for (const char of chars) {
    const run = runs.at(-1);
    if (run !== undefined && last?.precedes(char.id)) run.text += char.ch;
    else runs.push(new Run(char.id, char.ch));
    last = char.id;
  }
  return Runs.leaves(runs).map((run) => ({
    key: run.first.key,
    inputs: [run.text],
    name: () => run.first.bytes,
    bytes: () => run.leaf,
  }));
}

/**
 * A rich text's mark leaves, `0x0A ‖ scalar(first) ‖ scalar(last) ‖ lp(key) ‖ val(value)`, keyed
 * `scalar(first) ‖ lp(key)` and ordered by (rank, key).
 */
function markLeaves(chars: readonly Char[]): Leaf[] {
  return markRuns(chars).flatMap(([from, to, key, value]): Leaf[] => {
    const first = chars[from]?.id;
    const last = chars[to - 1]?.id;
    if (first === undefined || last === undefined) return [];
    const name = Values.utf8(key);
    return [
      {
        key: `${first.key}\u0000${key}`,
        inputs: [last.key, value],
        name: () => new Grammar().id(first).lp(name).bytes,
        bytes: () => new Grammar().byte(MARK).id(first).id(last).lp(name).value(value).bytes,
      },
    ];
  });
}
