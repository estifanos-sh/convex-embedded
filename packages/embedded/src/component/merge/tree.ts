import { sha256Digest } from "../../lib/sha";
import { vu32 } from "../../merge/bytes";
import { binary, unbinary } from "../../merge/identity";
import { Key } from "./key";
import { Packer } from "./packer";
import { Unpacker } from "./unpacker";

/**
 * A leaf holds at most this many entries and bytes; past either it splits on the next bit of its
 * keys' hashes, and it merges into its parent once the parent's whole subtree fits again. A fold
 * touches at most one leaf per unit of its budget, so these bound what one fold reads and writes.
 */
const LEAF_ENTRIES = 64;
export const LEAF_BYTES = 8 * 1024;
/**
 * Bits of position one directory node spans: it names every leaf and child node within that many
 * bits below its own position, so it holds at most `2 ** STRIDE` entries whatever the tree holds.
 */
const STRIDE = 6;
/**
 * Index ranges one read of a tree's pages may spend. Touched pages that sit side by side share a
 * range; runs are joined across untouched ones only past this many, so a fold rarely reads a page
 * it does not touch.
 */
export const RANGES = 256;
/** A directory node's page sits at this mark and its position, before every leaf. */
export const NODE = "/";
const encoder = new TextEncoder();

/**
 * One entry of a directory node: a leaf, or a child node standing for its subtree, with the
 * digest of its page and the entries and bytes it holds.
 */
export interface Named {
  readonly position: string;
  readonly digest: string;
  readonly count: number;
  readonly size: number;
  readonly branch: boolean;
}

/** A tree after an update: its root and the pages (leaves and directory nodes) it writes and drops. */
export interface TreeUpdate {
  readonly root: string;
  readonly written: ReadonlyMap<string, Uint8Array>;
  readonly removed: readonly string[];
}

/** Reads the pages of one tree that fall in each inclusive `[first, last]` position range. */
export type TreeRead = (
  ranges: readonly (readonly [string, string])[],
) => Promise<ReadonlyMap<string, ArrayBuffer>>;

/** A tree's entries: each key, a {@link Key} byte string, and its payload. */
export type Entries = Map<string, Uint8Array>;

/** Where a walk of a tree's entries stands: the leaf it reached, and the last key it took there. */
export interface Walked {
  readonly leaf: string;
  readonly key: string;
}

export type Changes = ReadonlyMap<string, (held: Uint8Array | undefined) => Uint8Array | undefined>;

/** An arena that disagrees with the history it names; never thrown past the fold that finds it. */
export class Finding extends Error {}

const digestOf = (bytes: Uint8Array): string => {
  const out = new Uint8Array(bytes.length + 11);
  out.set(encoder.encode("arena/page\0"));
  out.set(bytes, 11);
  return binary(sha256Digest(out));
};

/**
 * Leading bits of a scoped key's position that its scope's hash decides, so every key of one scope
 * sits under one prefix; two strides, so a scope costs one directory node more than a key.
 */
const SCOPE = 2 * STRIDE;

const hashed = (key: string): string =>
  Array.from(sha256Digest(unbinary(key)), (byte) => byte.toString(2).padStart(8, "0")).join("");

/**
 * A key's position bits, a leaf's position being a prefix of every key it holds: its hash, led by
 * its scope's for a scoped key. One update or read hashes each key it touches once: `paths` holds
 * what it has hashed.
 */
const bits = (key: string, paths: Map<string, string>): string => {
  const held = paths.get(key);
  if (held !== undefined) return held;
  const scope = Key.scopeOf(key);
  const own = hashed(key);
  const path = scope === undefined ? own : hashed(scope).slice(0, SCOPE) + own.slice(SCOPE);
  paths.set(key, path);
  return path;
};

/** The bytes an entry takes on its leaf: its key and payload, each framed. */
const sizeOf = (key: string, payload: Uint8Array): number =>
  vu32(key.length).length + key.length + vu32(payload.length).length + payload.length;

const fits = (count: number, size: number): boolean =>
  count <= 1 || (count <= LEAF_ENTRIES && size <= LEAF_BYTES);

const byKey = ([left]: readonly [string, unknown], [right]: readonly [string, unknown]) =>
  left < right ? -1 : left > right ? 1 : 0;

/** The node whose span holds an entry at `position`: the stride boundary at or above it. */
const spanOf = (position: string, branch: boolean): string =>
  position.slice(
    0,
    branch ? position.length - STRIDE : position.length - (position.length % STRIDE),
  );

const EMPTY = digestOf(new Packer().count(0).bytes);
/** Bytes of a page digest. */
const DIGEST = 32;

/**
 * A key-value tree whose pages are keyed by tree position — a prefix of the bits of their keys'
 * hashes — so its shape is a function of its entries alone: a leaf splits past its bounds and
 * merges back once its parent's whole subtree fits. Its directory is paged too: a node every
 * `STRIDE` bits names the leaves and child nodes within its span with their digests and totals, so
 * a read or update loads one node per stride on the paths it touches, never the whole directory,
 * and the root is the top node's digest.
 */
export class Tree {
  /** The root of a tree holding nothing. */
  static readonly empty = EMPTY;

  /** A key's hash bits, which a leaf's position prefixes. */
  static bits(this: void, key: string, paths: Map<string, string>): string {
    return bits(key, paths);
  }

  /** The digest a page is named by. */
  static digest(this: void, bytes: Uint8Array): string {
    return digestOf(bytes);
  }

  /**
   * At most `limit` inclusive position ranges covering every `wanted` position of `order` (a
   * tree's known positions, ascending). Runs are joined across the lightest gaps not wanted until
   * they fit — each position weighs one, or what `weights` names (the bytes a leaf or an unread
   * subtree holds) — so the read spends the least extra its budget allows.
   */
  static ranges(
    order: readonly string[],
    wanted: ReadonlySet<string>,
    limit = RANGES,
    weights?: ReadonlyMap<string, number>,
  ): [string, string][] {
    const at = order.flatMap((position, index) => (wanted.has(position) ? [index] : []));
    const weight = (from: number, to: number) => {
      if (weights === undefined) return to - from;
      let total = 0;
      for (let index = from; index < to; index += 1) total += weights.get(order[index] ?? "") ?? 1;
      return total;
    };
    const gaps = at
      .slice(1)
      .map((index, gap) => ({ gap, width: weight((at[gap] ?? 0) + 1, index) }));
    const apart = gaps.filter(({ width }) => width > 0);
    const joined = new Set([
      ...gaps.filter(({ width }) => width === 0).map(({ gap }) => gap),
      ...apart
        .toSorted((left, right) => left.width - right.width || left.gap - right.gap)
        .slice(0, Math.max(0, apart.length + 1 - limit))
        .map(({ gap }) => gap),
    ]);
    const ranges: [string, string][] = [];
    let start = at[0];
    for (const [index, position] of at.entries()) {
      if (joined.has(index)) continue;
      ranges.push([order[start ?? 0] ?? "", order[position] ?? ""]);
      start = at[index + 1];
    }
    return ranges;
  }

  /**
   * The entries of the node at `prefix`, checked against the digest its parent names it by. A node
   * page is its entries in position order, each its position past `prefix` (a branch's whole
   * stride, a leaf's fewer bits) as a shape byte (`STRIDE + 1` for a branch, else the bits' count)
   * and the bits, its page's digest, and its entries and bytes.
   */
  static node(bytes: ArrayBuffer | undefined, prefix: string, digest: string): Named[] {
    if (bytes === undefined) throw new Finding(`arena node ${prefix} is missing`);
    const view = new Uint8Array(bytes);
    if (digestOf(view) !== digest) throw new Finding(`arena node ${prefix} is corrupt`);
    const malformed = () => new Finding(`arena node ${prefix} is malformed`);
    const page = new Unpacker(view, malformed);
    const length = page.count();
    if (length === 0 && prefix !== "") throw malformed();
    const entries: Named[] = [];
    for (let index = 0; index < length; index += 1) {
      const shape = page.byte();
      const branch = shape === STRIDE + 1;
      const width = branch ? STRIDE : shape;
      const value = page.byte();
      if (width >= STRIDE + (branch ? 1 : 0) || value >= 1 << width) throw malformed();
      const position = prefix + (width === 0 ? "" : value.toString(2).padStart(width, "0"));
      const held = binary(page.raw(DIGEST));
      const count = page.count();
      const size = page.count();
      if (count < 1) throw malformed();
      const last = entries.at(-1);
      if (last !== undefined && (last.position >= position || position.startsWith(last.position))) {
        throw malformed();
      }
      entries.push({ position, digest: held, count, size, branch });
    }
    page.end();
    return entries;
  }

  static #nodeBytes(prefix: string, entries: readonly Named[]): Uint8Array {
    const page = new Packer().count(entries.length);
    for (const { branch, position, digest, count, size } of entries.toSorted((left, right) =>
      left.position < right.position ? -1 : 1,
    )) {
      const bits = position.slice(prefix.length);
      page
        .byte(branch ? STRIDE + 1 : bits.length)
        .byte(bits.length === 0 ? 0 : Number.parseInt(bits, 2))
        .raw(unbinary(digest))
        .count(count)
        .count(size);
    }
    return page.bytes;
  }

  /**
   * A leaf's entries, checked against the digest the node entry naming it gives: a digest chained
   * to the root names exactly the bytes the update that placed those keys wrote. A leaf page is
   * its entries in key order, each its key's bytes and its payload, framed.
   */
  static leaf(bytes: ArrayBuffer | undefined, named: Named): Entries {
    if (bytes === undefined) throw new Finding(`arena leaf ${named.position} is missing`);
    const view = new Uint8Array(bytes);
    if (digestOf(view) !== named.digest) {
      throw new Finding(`arena leaf ${named.position} is corrupt`);
    }
    const page = new Unpacker(view, () => new Finding("arena leaf is malformed"));
    const entries: Entries = new Map();
    for (let length = page.count(); length > 0; length -= 1)
      entries.set(binary(page.framed()), page.framed());
    page.end();
    return entries;
  }

  static #made(position: string, entries: ReadonlyMap<string, Uint8Array>) {
    const page = new Packer().count(entries.size);
    for (const [key, payload] of [...entries].toSorted(byKey))
      page.framed(unbinary(key)).framed(payload);
    const { bytes } = page;
    let size = 0;
    for (const [key, payload] of entries) size += sizeOf(key, payload);
    return {
      bytes,
      named: { position, digest: digestOf(bytes), count: entries.size, size, branch: false },
    };
  }

  /**
   * The tree whose root is `root` after applying `changes`, reading pages through `read`: each
   * change maps the entry its key holds (or `undefined`) to the one it holds after (or `undefined`
   * to drop it). A key lives in the leaf its hash bits extend, or, where none does, in a new leaf
   * beneath the deepest interior position they reach. Only the directory nodes on the changed
   * keys' paths are read, and a child node off them stands in its parent by its totals. A page
   * whose bytes do not digest to the name its node gives it is a finding: the tree is dropped,
   * never trusted. A page in `held` was read already and is not read again.
   */
  static async update(
    root: string,
    changes: Changes,
    source: TreeRead,
    held: ReadonlyMap<string, ArrayBuffer> = new Map(),
  ): Promise<TreeUpdate> {
    /** The `wanted` pages among the tree's known positions `order`, each held one not read again. */
    const read = async (order: readonly string[], wanted: ReadonlySet<string>) => {
      const out = new Map<string, ArrayBuffer>();
      const rest = new Set<string>();
      for (const position of wanted) {
        const kept = held.get(position);
        if (kept === undefined) rest.add(position);
        else out.set(position, kept);
      }
      if (rest.size === 0) return out;
      for (const [position, bytes] of await source(Tree.ranges(order, rest))) {
        out.set(position, bytes);
      }
      return out;
    };
    /** Every directory node read, by position, with its bytes and entries. */
    const nodes = new Map<string, { bytes: Uint8Array; entries: Named[] }>();
    const load = async (wanted: ReadonlyMap<string, string>) => {
      if (wanted.size === 0) return;
      const known = [...nodes.values()].flatMap(({ entries }) =>
        entries.flatMap((entry) => (entry.branch ? [NODE + entry.position] : [])),
      );
      const order = [
        ...new Set([...known, ...[...wanted.keys()].map((at) => NODE + at)]),
      ].toSorted();
      const pages = await read(order, new Set([...wanted.keys()].map((at) => NODE + at)));
      for (const [prefix, digest] of wanted) {
        const bytes = pages.get(NODE + prefix);
        const entries = Tree.node(bytes, prefix, digest);
        nodes.set(prefix, { bytes: new Uint8Array(bytes ?? new ArrayBuffer(0)), entries });
      }
    };
    if (root !== EMPTY) await load(new Map([["", root]]));
    const branches = () =>
      new Map(
        [...nodes.values()].flatMap(({ entries }) =>
          entries.flatMap((entry) => (entry.branch ? [[entry.position, entry] as const] : [])),
        ),
      );
    // Each round reads the nodes one stride further down every changed key's path.
    const paths = new Map<string, string>();
    const hashed = [...changes.keys()].map((key) => ({ key, bits: bits(key, paths) }));
    for (;;) {
      const wanted = new Map<string, string>();
      for (const { bits: path } of hashed) {
        let prefix: string | undefined = "";
        while (prefix !== undefined) {
          const node = nodes.get(prefix);
          if (node === undefined) break;
          const entry = node.entries.find(({ position }) => path.startsWith(position));
          prefix = undefined;
          if (entry === undefined || !entry.branch) break;
          if (nodes.has(entry.position)) prefix = entry.position;
          else wanted.set(entry.position, entry.digest);
        }
      }
      if (wanted.size === 0) break;
      await load(wanted);
    }

    /** Leaves the loaded nodes name, and child nodes still unread, which stand by their totals. */
    const named = new Map<string, Named>();
    const opaque = new Map<string, Named>();
    const index = () => {
      named.clear();
      opaque.clear();
      for (const { entries } of nodes.values()) {
        for (const entry of entries) {
          if (!entry.branch) named.set(entry.position, entry);
          else if (!nodes.has(entry.position)) opaque.set(entry.position, entry);
        }
      }
    };
    index();
    const loaded = new Map<string, Entries>();
    const fetch = async (positions: Iterable<string>) => {
      const missing = new Set(
        [...positions].filter((position) => named.has(position) && !loaded.has(position)),
      );
      if (missing.size === 0) return;
      const order = [...named.keys(), ...opaque.keys()].toSorted();
      const pages = await read(order, missing);
      for (const position of missing) {
        const held = named.get(position);
        if (held !== undefined) {
          loaded.set(position, Tree.leaf(pages.get(position), held));
        }
      }
    };
    /** Read every node beneath `prefix`, so its whole subtree is leaves this update knows. */
    const expand = async (prefix: string) => {
      for (;;) {
        const wanted = new Map(
          [...branches()].flatMap(([position, entry]) =>
            position.startsWith(prefix) && !nodes.has(position)
              ? [[position, entry.digest] as const]
              : [],
          ),
        );
        if (wanted.size === 0) break;
        await load(wanted);
      }
      index();
    };

    const interior = new Set<string>();
    for (const position of [...named.keys(), ...opaque.keys()]) {
      for (let depth = 0; depth < position.length; depth += 1) {
        interior.add(position.slice(0, depth));
      }
    }
    for (const position of opaque.keys()) interior.add(position);
    const homes = new Map<string, string[]>();
    for (const { key, bits: path } of hashed) {
      let home = "";
      while (interior.has(home)) home = path.slice(0, home.length + 1);
      const held = homes.get(home);
      if (held === undefined) homes.set(home, [key]);
      else held.push(key);
    }
    await fetch(homes.keys());

    /** Every leaf's totals after the update, and every unread child node's. */
    const next = new Map<string, { readonly count: number; readonly size: number }>([
      ...named,
      ...opaque,
    ]);
    const contents = new Map<string, Entries>();
    const place = (position: string, entries: Entries) => {
      if (entries.size === 0) return;
      let size = 0;
      for (const [key, payload] of entries) size += sizeOf(key, payload);
      if (fits(entries.size, size)) {
        contents.set(position, entries);
        next.set(position, { count: entries.size, size });
        return;
      }
      const halves = [new Map<string, Uint8Array>(), new Map<string, Uint8Array>()] as const;
      for (const [key, payload] of entries) {
        halves[bits(key, paths)[position.length] === "0" ? 0 : 1].set(key, payload);
      }
      place(`${position}0`, halves[0]);
      place(`${position}1`, halves[1]);
    };
    const shrunk: string[] = [];
    for (const [home, keys] of homes) {
      const held = new Map(loaded.get(home) ?? []);
      let delta = 0;
      for (const key of keys) {
        const before = held.get(key);
        const after = changes.get(key)?.(before);
        if (before !== undefined) delta -= sizeOf(key, before);
        if (after === undefined) held.delete(key);
        else {
          held.set(key, after);
          delta += sizeOf(key, after);
        }
      }
      next.delete(home);
      place(home, held);
      if (held.size < (loaded.get(home)?.size ?? 0) || delta < 0) shrunk.push(home);
    }
    // A leaf that lost entries may leave an ancestor whose whole subtree fits one leaf again: the
    // highest such ancestor takes every leaf beneath it, so the shape is the entry set's alone.
    // An unread child node counts by its totals; one inside the merge is read first.
    // Every prefix's totals, summed once from `next` and again only after a merge changes it.
    let totals: Map<string, { count: number; size: number }> | undefined;
    const subtree = (prefix: string) => {
      if (totals === undefined) {
        totals = new Map();
        for (const [position, held] of next) {
          for (let depth = 0; depth <= position.length; depth += 1) {
            const at = position.slice(0, depth);
            const sum = totals.get(at) ?? { count: 0, size: 0 };
            sum.count += held.count;
            sum.size += held.size;
            totals.set(at, sum);
          }
        }
      }
      return totals.get(prefix) ?? { count: 0, size: 0 };
    };
    for (const home of shrunk) {
      let top: string | undefined;
      for (let depth = home.length - 1; depth >= 0; depth -= 1) {
        const parent = home.slice(0, depth);
        const { count, size } = subtree(parent);
        if (!fits(count, size)) break;
        top = parent;
      }
      if (top === undefined) continue;
      totals = undefined;
      const hidden = [...opaque.keys()].filter((position) => position.startsWith(top));
      if (hidden.length > 0) {
        await expand(top);
        for (const position of hidden) next.delete(position);
        for (const [position, held] of named) {
          if (position.startsWith(top) && !next.has(position) && !contents.has(position)) {
            next.set(position, held);
          }
        }
      }
      const under = [...next.keys()].filter((position) => position.startsWith(top));
      await fetch(under.filter((position) => !contents.has(position)));
      const merged: Entries = new Map();
      for (const position of under) {
        for (const [key, payload] of contents.get(position) ?? loaded.get(position) ?? []) {
          merged.set(key, payload);
        }
        next.delete(position);
        contents.delete(position);
      }
      place(top, merged);
    }

    const written = new Map<string, Uint8Array>();
    const leaves = new Map<string, Named>();
    for (const position of next.keys()) {
      if (opaque.has(position)) continue;
      const entries = contents.get(position);
      const held = named.get(position);
      if (entries === undefined) {
        if (held !== undefined) leaves.set(position, held);
        continue;
      }
      const { bytes, named: made } = Tree.#made(position, entries);
      leaves.set(position, made);
      if (held?.digest !== made.digest) written.set(position, bytes);
    }
    const removed = [...named.keys()].filter((position) => !leaves.has(position));

    // Nodes deepest first: each names its leaves and child nodes, a changed child by its new page.
    const spans = new Map<string, Named[]>();
    const enter = (entry: Named) => {
      const span = spanOf(entry.position, entry.branch);
      const held = spans.get(span);
      if (held === undefined) spans.set(span, [entry]);
      else held.push(entry);
    };
    for (const entry of leaves.values()) enter(entry);
    for (const [position, entry] of opaque) if (next.has(position)) enter(entry);
    const pending = new Set(spans.keys());
    for (const span of pending) {
      for (let depth = span.length - STRIDE; depth >= 0; depth -= STRIDE) {
        pending.add(span.slice(0, depth));
      }
    }
    let top = EMPTY;
    for (const span of [...pending].toSorted((left, right) => right.length - left.length)) {
      const entries = spans.get(span) ?? [];
      if (entries.length === 0) continue;
      const bytes = Tree.#nodeBytes(span, entries);
      const digest = digestOf(bytes);
      if (span === "") top = digest;
      else {
        enter({
          position: span,
          digest,
          count: entries.reduce((total, entry) => total + entry.count, 0),
          size: entries.reduce((total, entry) => total + entry.size, 0),
          branch: true,
        });
      }
      const before = nodes.get(span)?.bytes;
      if (before === undefined || digestOf(before) !== digest) written.set(NODE + span, bytes);
    }
    const kept = new Set([...spans.keys()].filter((span) => (spans.get(span)?.length ?? 0) > 0));
    for (const span of nodes.keys()) if (!kept.has(span)) removed.push(NODE + span);
    return { root: top, written, removed };
  }

  /**
   * Every entry of `scope` (a scoped key's scope, {@link Key.scope}) the tree `root` holds, in key
   * order. The scope's keys share its prefix, so this reads the nodes on the
   * path to it one at a time, then every node and leaf beneath it in one range each, and never
   * the rest of the tree; each page is checked against the node naming it.
   */
  static async scan(root: string, scope: string, read: TreeRead): Promise<[string, Uint8Array][]> {
    if (root === EMPTY) return [];
    const prefix = hashed(scope).slice(0, SCOPE);
    const near = (position: string) => position.startsWith(prefix) || prefix.startsWith(position);
    let beneath: ReadonlyMap<string, ArrayBuffer> | undefined;
    const leaves: Named[] = [];
    let pending: { position: string; digest: string }[] = [{ position: "", digest: root }];
    while (pending.length > 0) {
      const next: Named[] = [];
      for (const { position, digest } of pending) {
        const page = NODE + position;
        let bytes: ArrayBuffer | undefined;
        if (position.startsWith(prefix)) {
          beneath ??= await read([[NODE + prefix, `${NODE}${prefix}2`]]);
          bytes = beneath.get(page);
        } else bytes = (await read([[page, page]])).get(page);
        for (const entry of Tree.node(bytes, position, digest)) {
          if (!near(entry.position)) continue;
          if (entry.branch) next.push(entry);
          else leaves.push(entry);
        }
      }
      pending = next;
    }
    const ranges: [string, string][] = leaves
      .filter(({ position }) => !position.startsWith(prefix))
      .map(({ position }) => [position, position]);
    if (leaves.some(({ position }) => position.startsWith(prefix))) {
      ranges.push([prefix, `${prefix}2`]);
    }
    const pages = ranges.length === 0 ? new Map<string, ArrayBuffer>() : await read(ranges);
    const out: [string, Uint8Array][] = [];
    for (const named of leaves) {
      for (const [key, payload] of Tree.leaf(pages.get(named.position), named)) {
        if (Key.scopeOf(key) === scope) out.push([key, payload]);
      }
    }
    return out.toSorted(byKey);
  }

  /**
   * The tree's entries after `after`, leaf by leaf in position order and in key order within a
   * leaf, each handed to `take` until it declines one: `done` once every entry was taken, and `at`
   * the last one taken, where the next walk resumes. Each page is read alone and checked against
   * the node naming it, so a walk reads the nodes on the path to where it resumes, those it
   * enters, and the leaves it takes from, never the rest of the tree.
   */
  static async walk(
    root: string,
    after: Walked | undefined,
    take: (key: string, payload: Uint8Array) => Promise<boolean>,
    read: TreeRead,
  ): Promise<{ readonly done: boolean; readonly at: Walked | undefined }> {
    let at = after;
    if (root === EMPTY) return { done: true, at };
    const page = async (position: string) => (await read([[position, position]])).get(position);
    const visit = async (prefix: string, digest: string): Promise<boolean> => {
      for (const entry of Tree.node(await page(NODE + prefix), prefix, digest)) {
        // Leaves are prefix-free, so position order is the walk's: a subtree wholly before the
        // leaf the walk stopped in was taken whole.
        if (
          after !== undefined &&
          entry.position < after.leaf &&
          !after.leaf.startsWith(entry.position)
        )
          continue;
        if (entry.branch) {
          if (!(await visit(entry.position, entry.digest))) return false;
          continue;
        }
        const resumed = after !== undefined && entry.position === after.leaf;
        for (const [key, payload] of Tree.leaf(await page(entry.position), entry)) {
          if (resumed && key <= after.key) continue;
          if (!(await take(key, payload))) return false;
          at = { leaf: entry.position, key };
        }
      }
      return true;
    };
    return { done: await visit("", root), at };
  }

  /**
   * Every entry the tree holds, in key order, read whole and checked: each node and leaf digests
   * to the name its parent gives it, names only positions within its span, and carries its
   * subtree's totals; every leaf sits where the tree's shape puts it — none past its bounds, and
   * none whose parent's whole subtree fits one leaf — and every page the tree holds is named.
   */
  static async entries(root: string, read: TreeRead): Promise<[string, Uint8Array][]> {
    const pages = new Map(await read([["", "~"]]));
    if (root === EMPTY) {
      if (pages.size > 0) throw new Finding("an empty arena tree holds pages");
      return [];
    }
    const leaves: Named[] = [];
    const named = new Set<string>();
    const pending: { prefix: string; digest: string; count?: number; size?: number }[] = [
      { prefix: "", digest: root },
    ];
    for (let next = pending.pop(); next !== undefined; next = pending.pop()) {
      named.add(NODE + next.prefix);
      const entries = Tree.node(pages.get(NODE + next.prefix), next.prefix, next.digest);
      const count = entries.reduce((total, entry) => total + entry.count, 0);
      const size = entries.reduce((total, entry) => total + entry.size, 0);
      if (
        (next.count !== undefined && next.count !== count) ||
        (next.size !== undefined && next.size !== size)
      ) {
        throw new Finding(`arena node ${next.prefix} disagrees with its parent`);
      }
      for (const entry of entries) {
        if (entry.branch) {
          pending.push({
            prefix: entry.position,
            digest: entry.digest,
            count: entry.count,
            size: entry.size,
          });
        } else leaves.push(entry);
      }
    }
    // Every prefix's subtree totals, summed once from the leaves beneath it.
    const subtrees = new Map<string, { count: number; size: number }>();
    for (const held of leaves) {
      for (let depth = 0; depth < held.position.length; depth += 1) {
        const prefix = held.position.slice(0, depth);
        const totals = subtrees.get(prefix) ?? { count: 0, size: 0 };
        totals.count += held.count;
        totals.size += held.size;
        subtrees.set(prefix, totals);
      }
    }
    const out: [string, Uint8Array][] = [];
    for (const held of leaves) {
      named.add(held.position);
      if (!fits(held.count, held.size)) {
        throw new Finding(`arena leaf ${held.position} is past its bounds`);
      }
      const parent = subtrees.get(held.position.slice(0, -1));
      if (held.position !== "" && parent !== undefined && fits(parent.count, parent.size)) {
        throw new Finding(`arena leaf ${held.position} should merge`);
      }
      out.push(...Tree.leaf(pages.get(held.position), held));
    }
    const stray = [...pages.keys()].find((position) => !named.has(position));
    if (stray !== undefined) throw new Finding(`arena page ${stray} is named by no node`);
    return out.toSorted(byKey);
  }
}
