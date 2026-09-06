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

import { concat, hex, IdentityError, ACTOR_BYTES } from "./identity.js";

const DEPTH = ACTOR_BYTES * 8;

const encoder = new TextEncoder();

const u64 = (value: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  let rest = value;
  for (let index = 7; index >= 0; index -= 1) {
    out[index] = Number(rest & 0xffn);
    rest >>= 8n;
  }
  return out;
};

const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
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
const emptyHash = async (depth: number): Promise<Uint8Array> => {
  if (emptyHashes === undefined) {
    emptyHashes = [];
    for (let level = 0; level <= DEPTH; level += 1) {
      emptyHashes.push(await sha256(Uint8Array.of(2, level)));
    }
  }
  return emptyHashes[depth]!;
};

const trie = async (
  entries: readonly ClockEntry[],
  depth: number,
  start: number,
  end: number,
): Promise<Node> => {
  if (start === end) return { hash: await emptyHash(depth), max: 0n };
  if (depth === DEPTH) {
    if (end - start !== 1) throw new IdentityError("nonCanonicalText");
    const entry = entries[start]!;
    return {
      hash: await sha256(concat(Uint8Array.of(0), entry.actor, u64(entry.counter), u64(entry.height))),
      max: entry.height,
    };
  }
  // Entries are sorted by actor bytes, so one scan splits this depth's zero and one halves.
  let split = start;
  while (split < end && bit(entries[split]!.actor, depth) === 0) split += 1;
  const left = await trie(entries, depth + 1, start, split);
  const right = await trie(entries, depth + 1, split, end);
  const max = left.max > right.max ? left.max : right.max;
  return {
    hash: await sha256(concat(Uint8Array.of(1, depth), left.hash, right.hash, u64(max))),
    max,
  };
};

/** The clock's own root, and the greatest height any leaf beneath it proves. */
export const clockRoot = async (entries: readonly ClockEntry[]): Promise<Node> => {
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
export const contextRoot = async (
  lineageKey: Uint8Array,
  epoch: bigint,
  entries: readonly ClockEntry[],
): Promise<string> => {
  const clock = await clockRoot(entries);
  const root = await sha256(
    concat(
      Uint8Array.of(3),
      encoder.encode("convex-crdt-context/v1"),
      lineageKey,
      u64(epoch),
      clock.hash,
      u64(clock.max),
    ),
  );
  return `cc1_${hex(root)}`;
};

/**
 * An admitted group's causal height: one past the greatest its context proves.
 *
 * Never supplied by the author and never taken from the envelope — a caller that could choose its
 * own height could outrank every group it had actually seen.
 */
export const derivedHeight = (maximum: bigint): bigint => {
  if (maximum >= 0xffff_ffff_ffff_ffffn) throw new IdentityError("outOfRange");
  return maximum + 1n;
};

export { u64, bit, compareActor };
