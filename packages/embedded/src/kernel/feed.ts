/**
 * The terminal feed and its prefix digest chain.
 *
 * A field's feed is the ordered record of what settled, and a prefix digest chains every entry into
 * one value. A replica that reproduces the digest has reproduced the whole history behind it, which
 * is what lets a receipt prove progress without shipping the history again.
 *
 * Ordering is by Convex commit time, never by creation time: `_creationTime` is assigned when a
 * function starts, so two transactions can be created in one order and commit in the other
 * (`law:crdt-feed-order`).
 */

import { concat, hex } from "./identity.js";

const encoder = new TextEncoder();

/** The seven codes a durable feed member may carry; `identityConflict` never reaches one. */
const DISPOSITION_TAGS: Record<string, number> = {
  applied: 0,
  staleEpoch: 1,
  limitExceeded: 2,
  dependencyRejected: 3,
  dependencyExcluded: 4,
  invalidGroup: 5,
  bundleRejected: 6,
};

export type FeedMember = {
  readonly groupIdHex: string;
  readonly disposition: string;
  readonly capsuleDigestHex: string;
};

const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

const fromHex = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

const i64 = (value: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  let rest = BigInt.asUintN(64, value);
  for (let index = 7; index >= 0; index -= 1) {
    out[index] = Number(rest & 0xffn);
    rest >>= 8n;
  }
  return out;
};

const u64 = i64;

const u16 = (value: number): Uint8Array => Uint8Array.of((value >>> 8) & 0xff, value & 0xff);

/**
 * `CausalScope`: a field lineage bound to one epoch.
 *
 * Everything causal is scoped this way, so a digest proven for one epoch can never be replayed
 * against another — which is what makes a restore a genuinely fresh generation.
 */
export const causalScope = (lineageKey: Uint8Array, epoch: bigint): Uint8Array =>
  concat(lineageKey, u64(epoch));

/** An epoch with no entries still has a prefix, so every feed starts somewhere nameable. */
export const genesisPrefixDigest = async (scope: Uint8Array): Promise<string> =>
  hex(await sha256(concat(encoder.encode("convex-crdt/feed-prefix/genesis/v1\0"), scope)));

/**
 * One entry's digest: its commit time, its outer owner, and its members in official order.
 *
 * Component ids, creation times, physical hints, and transport cursors are all excluded — an entry
 * is a statement about what settled, not about the machinery that carried it, so two deployments
 * folding the same history reach the same digest.
 */
export const entryBytes = (
  scope: Uint8Array,
  committedAt: bigint,
  outerOwner: Uint8Array,
  members: readonly FeedMember[],
): Uint8Array => {
  const parts: Uint8Array[] = [
    encoder.encode("convex-crdt/feed-entry/v1\0"),
    scope,
    i64(committedAt),
    outerOwner,
    u16(members.length),
  ];
  for (const member of members) {
    const tag = DISPOSITION_TAGS[member.disposition];
    if (tag === undefined) throw new Error(`disposition ${member.disposition} is not durable`);
    parts.push(fromHex(member.groupIdHex), Uint8Array.of(tag), fromHex(member.capsuleDigestHex));
  }
  return concat(...parts);
};

export const entryDigest = async (
  scope: Uint8Array,
  committedAt: bigint,
  outerOwner: Uint8Array,
  members: readonly FeedMember[],
): Promise<string> => hex(await sha256(entryBytes(scope, committedAt, outerOwner, members)));

/**
 * The chain step: the prefix through `N` is the prefix through `N-1` and the `N`th entry.
 *
 * Every terminal entry advances it, rejections included. A rejected entry may leave the causal and
 * merge-state roots untouched while still moving this one, because delivery happened either way
 * and a replica must be able to tell that it has seen it.
 */
export const prefixStep = async (previous: string, entry: string): Promise<string> =>
  hex(
    await sha256(
      concat(
        encoder.encode("convex-crdt/feed-prefix/step/v1\0"),
        fromHex(previous),
        fromHex(entry),
      ),
    ),
  );

/** Folds a contiguous run of entries onto a base prefix, in commit order. */
export const foldPrefix = async (
  base: string,
  entries: readonly { readonly digest: string }[],
): Promise<string> => {
  let digest = base;
  for (const entry of entries) digest = await prefixStep(digest, entry.digest);
  return digest;
};

export { DISPOSITION_TAGS };
