/**
 * The sparse causal-context clock: what one author had seen when it wrote.
 *
 * A context is a set of `(actor, counter, height)` leaves in a 128-level binary trie keyed by the
 * actor's bits. It is sparse because almost every subtree is empty and every empty subtree at a
 * given depth hashes the same, so a context naming two actors costs two paths rather than 2^128
 * nodes.
 *
 * Each branch also carries the greatest height beneath it. That is what lets an admitted group
 * derive its own causal height from the root alone — one past the maximum the context proves —
 * without walking the leaves.
 */

import * as domain from "./domain.js";
import { ACTOR_BYTES, compareBytes, concat, hex, IdentityError } from "./identity.js";
import { sha256Sync } from "./hash.js";

const DEPTH = ACTOR_BYTES * 8;

const u64 = (value: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  let rest = value;
  for (let index = 7; index >= 0; index -= 1) {
    out[index] = Number(rest & 0xffn);
    rest >>= 8n;
  }
  return out;
};

export type ClockEntry = {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
};

type Node = { readonly hash: Uint8Array; readonly max: bigint };

const bit = (actor: Uint8Array, depth: number): number => {
  const byte = actor[depth >> 3];
  if (byte === undefined) throw new IdentityError("invalidLength");
  return (byte >> (7 - (depth & 7))) & 1;
};

/**
 * One hash per depth, and only 129 of them, because an empty subtree's contents are known: it has
 * none. Depth is hashed in so an empty subtree at one level cannot be substituted for another.
 */
const emptyHashes = new Map<number, Uint8Array>();
const emptyHash = (depth: number): Uint8Array => {
  let hash = emptyHashes.get(depth);
  if (hash === undefined) {
    hash = sha256Sync(Uint8Array.of(2, depth));
    emptyHashes.set(depth, hash);
  }
  return hash;
};

const trie = (entries: readonly ClockEntry[], depth: number): Node => {
  const [entry] = entries;
  if (entry === undefined) return { hash: emptyHash(depth), max: 0n };
  if (depth === DEPTH) {
    if (entries.length !== 1) throw new IdentityError("nonCanonicalText");
    return {
      hash: sha256Sync(
        concat(Uint8Array.of(0), entry.actor, u64(entry.counter), u64(entry.height)),
      ),
      max: entry.height,
    };
  }
  // Entries are sorted by actor bytes, so the first one bit at this depth splits the halves.
  const ones = entries.findIndex((candidate) => bit(candidate.actor, depth) === 1);
  const zeros = ones < 0 ? entries.length : ones;
  const left = trie(entries.slice(0, zeros), depth + 1);
  const right = trie(entries.slice(zeros), depth + 1);
  const max = left.max > right.max ? left.max : right.max;
  return {
    hash: sha256Sync(concat(Uint8Array.of(1, depth), left.hash, right.hash, u64(max))),
    max,
  };
};

/** The clock's own root, and the greatest height any leaf beneath it proves. */
export const clockRoot = (entries: readonly ClockEntry[]): Node => {
  const sorted = [...entries].sort((left, right) => compareBytes(left.actor, right.actor));
  let previous: ClockEntry | undefined;
  for (const entry of sorted) {
    // One actor, one leaf: two leaves for one actor would make membership ambiguous.
    if (previous !== undefined && compareBytes(previous.actor, entry.actor) === 0) {
      throw new IdentityError("nonCanonicalText");
    }
    previous = entry;
  }
  return trie(sorted, 0);
};

/**
 * The published root: the clock bound to the one field lineage and epoch it belongs to.
 *
 * Scoping it here is what stops a context proven for one field being replayed against another.
 */
export const contextRoot = (
  lineageKey: Uint8Array,
  epoch: bigint,
  entries: readonly ClockEntry[],
): string => nodeRoot(lineageKey, epoch, clockRoot(entries));

const nodeRoot = (lineageKey: Uint8Array, epoch: bigint, clock: Node): string => {
  const root = sha256Sync(
    concat(Uint8Array.of(3), domain.CONTEXT, lineageKey, u64(epoch), clock.hash, u64(clock.max)),
  );
  return `cc_${hex(root)}`;
};

type TrieNode = Node & { readonly left: TrieNode | null; readonly right: TrieNode | null };

const leafNode = (entry: ClockEntry): TrieNode => ({
  hash: sha256Sync(concat(Uint8Array.of(0), entry.actor, u64(entry.counter), u64(entry.height))),
  max: entry.height,
  left: null,
  right: null,
});

const branchNode = (depth: number, left: TrieNode | null, right: TrieNode | null): TrieNode => {
  const leftHash = left?.hash ?? emptyHash(depth + 1);
  const rightHash = right?.hash ?? emptyHash(depth + 1);
  const leftMax = left?.max ?? 0n;
  const rightMax = right?.max ?? 0n;
  const max = leftMax > rightMax ? leftMax : rightMax;
  return {
    hash: sha256Sync(concat(Uint8Array.of(1, depth), leftHash, rightHash, u64(max))),
    max,
    left,
    right,
  };
};

const withEntry = (node: TrieNode | null, entry: ClockEntry, depth: number): TrieNode => {
  if (depth === DEPTH) return leafNode(entry);
  if (bit(entry.actor, depth) === 0) {
    return branchNode(depth, withEntry(node?.left ?? null, entry, depth + 1), node?.right ?? null);
  }
  return branchNode(depth, node?.left ?? null, withEntry(node?.right ?? null, entry, depth + 1));
};

/**
 * The same trie as {@link clockRoot}, kept between roots.
 *
 * A clock advances one actor at a time, so only that actor's path — 128 nodes — is rehashed and
 * every other subtree is shared with the previous trie. Nodes are never mutated, which is what
 * lets a fork of the clock share the whole structure. The hashes are exactly those `clockRoot`
 * produces for the same entries; an empty subtree is `null` here and `emptyHash(depth)` there.
 */
export class ClockTrie {
  readonly #root: TrieNode | null;

  private constructor(root: TrieNode | null) {
    this.#root = root;
  }

  static readonly EMPTY = new ClockTrie(null);

  with(entry: ClockEntry): ClockTrie {
    return new ClockTrie(withEntry(this.#root, entry, 0));
  }

  contextRoot(lineageKey: Uint8Array, epoch: bigint): string {
    return nodeRoot(lineageKey, epoch, this.#root ?? { hash: emptyHash(0), max: 0n });
  }
}
