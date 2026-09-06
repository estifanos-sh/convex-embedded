/**
 * Content-addressed node identity.
 *
 * Every root, edge, and pin in the kernel names a node by what it contains rather than by which row
 * happens to hold it. A physical id may accompany a reference as a lookup hint, but it is excluded
 * from the identity, so a duplicate copy can never make valid state unreadable and a stale hint can
 * never make it unfindable (`law:crdt-node-identity`).
 */

import { concat, hex } from "./identity.js";

/** The registered families, in the order their tags are assigned. */
export const NODE_FAMILIES = [
  "clock",
  "state",
  "directory",
  "settlement",
  "visibility",
  "capsule",
  "container",
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
  "value",
] as const;

export type NodeFamily = (typeof NODE_FAMILIES)[number];

export type NodeRef = {
  readonly family: NodeFamily;
  readonly codec: number;
  readonly canonicalLength: number;
  readonly rootHash: string;
};

const encoder = new TextEncoder();

const u16 = (value: number): Uint8Array => Uint8Array.of((value >>> 8) & 0xff, value & 0xff);

const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);

const fromHex = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

export const familyTag = (family: NodeFamily): number => NODE_FAMILIES.indexOf(family);

/**
 * A node's hash commits to its family, codec, and length as well as its bytes.
 *
 * Without those, one family's bytes could be presented as another's, and a length prefix could be
 * read two ways — so the four together are the identity, not the bytes alone.
 */
export const nodeContentHash = async (
  family: NodeFamily,
  codec: number,
  canonical: Uint8Array,
): Promise<string> =>
  hex(
    await sha256(
      concat(
        encoder.encode("convex-crdt/node-content/v1\0"),
        Uint8Array.of(familyTag(family)),
        u16(codec),
        u32(canonical.length),
        canonical,
      ),
    ),
  );

/** The complete reference for a run of canonical bytes. */
export const nodeRef = async (
  family: NodeFamily,
  codec: number,
  canonical: Uint8Array,
): Promise<NodeRef> => ({
  family,
  codec,
  canonicalLength: canonical.length,
  rootHash: await nodeContentHash(family, codec, canonical),
});

/** The reference's own canonical encoding, as it appears inside a parent node's bytes. */
export const encodeNodeRef = (ref: NodeRef): Uint8Array =>
  concat(
    Uint8Array.of(familyTag(ref.family)),
    u16(ref.codec),
    u32(ref.canonicalLength),
    fromHex(ref.rootHash),
  );

/** Whether bytes are the node a reference names — all four parts, never the digest alone. */
export const nodeMatches = async (ref: NodeRef, canonical: Uint8Array): Promise<boolean> =>
  ref.canonicalLength === canonical.length &&
  ref.rootHash === (await nodeContentHash(ref.family, ref.codec, canonical));
