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
import { concat, hex, IdentityError, ACTOR_BYTES } from "./identity.js";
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

const bit = (actor: Uint8Array, depth: number): number =>
  (actor[depth >> 3]! >> (7 - (depth & 7))) & 1;

const compareActor = (left: Uint8Array, right: Uint8Array): number => {
  for (let index = 0; index < ACTOR_BYTES; index += 1) {
    if (left[index] !== right[index]) return left[index]! - right[index]!;
  }
  return 0;
};

/**
 * One hash per depth, and only 129 of them, because an empty subtree's contents are known: it has
 * none. Depth is hashed in so an empty subtree at one level cannot be substituted for another.
 */
let emptyHashes: Uint8Array[] | undefined;
const emptyHash = (depth: number): Uint8Array => {
  if (emptyHashes === undefined) {
    emptyHashes = [];
    for (let level = 0; level <= DEPTH; level += 1) {
      emptyHashes.push(sha256Sync(Uint8Array.of(2, level)));
    }
  }
  return emptyHashes[depth]!;
};

const trie = (entries: readonly ClockEntry[], depth: number, start: number, end: number): Node => {
  if (start === end) return { hash: emptyHash(depth), max: 0n };
  if (depth === DEPTH) {
    if (end - start !== 1) throw new IdentityError("nonCanonicalText");
    const entry = entries[start]!;
    return {
      hash: sha256Sync(
        concat(Uint8Array.of(0), entry.actor, u64(entry.counter), u64(entry.height)),
      ),
      max: entry.height,
    };
  }
  // Entries are sorted by actor bytes, so one scan splits this depth's zero and one halves.
  let split = start;
  while (split < end && bit(entries[split]!.actor, depth) === 0) split += 1;
  const left = trie(entries, depth + 1, start, split);
  const right = trie(entries, depth + 1, split, end);
  const max = left.max > right.max ? left.max : right.max;
  return {
    hash: sha256Sync(concat(Uint8Array.of(1, depth), left.hash, right.hash, u64(max))),
    max,
  };
};

/** The clock's own root, and the greatest height any leaf beneath it proves. */
export const clockRoot = (entries: readonly ClockEntry[]): Node => {
  const sorted = [...entries].sort((left, right) => compareActor(left.actor, right.actor));
  for (let index = 1; index < sorted.length; index += 1) {
    // One actor, one leaf: two leaves for one actor would make membership ambiguous.
    if (compareActor(sorted[index - 1]!.actor, sorted[index]!.actor) === 0) {
      throw new IdentityError("nonCanonicalText");
    }
  }
  return trie(sorted, 0, 0, sorted.length);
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
): string => contextRootOf(lineageKey, epoch, clockRoot(entries));

const contextRootOf = (lineageKey: Uint8Array, epoch: bigint, clock: Node): string => {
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
    return contextRootOf(lineageKey, epoch, this.#root ?? { hash: emptyHash(0), max: 0n });
  }
}
