/**
 * The opaque identities a binding hands an application.
 *
 * Every one is copy-owned and structured-cloneable, and every one seals the field lineage and epoch
 * it belongs to. That scoping is the point: an identity minted for one field or one generation is
 * refused by another rather than silently resolving somewhere it was never authored
 * (`law:crdt-identity-token`).
 *
 * The `key` each carries is for equality, `Map` keys, and diagnostics. It is never accepted back as
 * authority — the bytes are the identity, and a key that looks right proves nothing.
 */

import { concat, hex } from "./identity.js";

const encoder = new TextEncoder();

const IDENTITY_MAGIC = encoder.encode("CCII");
const GROUP_MAGIC = encoder.encode("CCGI");
const VERSION = 1;

const LINEAGE_KEY_BYTES = 32;
const OPERATION_ID_BYTES = 25;
const GROUP_ID_BYTES = 24;

/** Identity kinds, in the tag order `law:crdt-identity-token` registers. */
export const IDENTITY_KINDS = ["operation", "container", "element", "node", "position"] as const;
export type IdentityKind = (typeof IDENTITY_KINDS)[number];

export type TokenRejection =
  | "scopeMismatch"
  | "wrongIdentityKind"
  | "unknownIdentity"
  | "unknownGroup"
  | "staleEpoch"
  | "malformedToken";

export class TokenError extends Error {
  constructor(readonly code: TokenRejection) {
    super(code);
  }
}

const u64 = (value: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  let rest = value;
  for (let index = 7; index >= 0; index -= 1) {
    out[index] = Number(rest & 0xffn);
    rest >>= 8n;
  }
  return out;
};

const fromHex = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

/** Unpadded base64url: a key travels in URLs, log lines, and object keys without escaping. */
const base64url = (bytes: Uint8Array): string => {
  let binary = "";
  for (const byte of bytes) binary += String.fromCharCode(byte);
  return btoa(binary).replace(/\+/g, "-").replace(/\//g, "_").replace(/=+$/, "");
};

export type ScopedToken = {
  /** The complete scoped token. Copy-owned, so a holder cannot mutate what the binding validated. */
  readonly bytes: ArrayBuffer;
  readonly key: string;
};

const token = (prefix: string, bytes: Uint8Array): ScopedToken => ({
  // The slice is redundant today — every caller builds its argument with `concat`, which returns a
  // fresh exact-size array, so `.buffer` is already the token's own. It stays because dropping it
  // would make copy-ownership depend on every future caller doing that: a subarray view would hand
  // the application a window onto a larger buffer it could then read past or mutate.
  bytes: bytes.slice().buffer,
  key: `${prefix}${base64url(bytes)}`,
});

/**
 * A causal identity: an operation, container, element, node, or sequence/tree position.
 *
 * The kind is sealed into the bytes rather than carried beside them, so a same-shaped identity
 * cannot be presented as a different kind by a caller who reconstructs the wrapper.
 */
export const identityToken = (
  lineageKey: Uint8Array,
  epoch: bigint,
  kind: IdentityKind,
  operationId: Uint8Array,
): ScopedToken => {
  if (lineageKey.length !== LINEAGE_KEY_BYTES || operationId.length !== OPERATION_ID_BYTES) {
    throw new TokenError("malformedToken");
  }
  const tag = IDENTITY_KINDS.indexOf(kind) + 1;
  return token(
    "ci1_",
    concat(IDENTITY_MAGIC, Uint8Array.of(VERSION, tag), lineageKey, u64(epoch), operationId),
  );
};

/**
 * A text scalar: its operation's token plus the offset within that insertion.
 *
 * The one structural identity a caller may construct, because a text insert returns a run and the
 * caller addresses scalars inside it. Admission still validates the operation's container, field,
 * epoch, and inserted count, so constructing it bypasses no provenance.
 */
export const scalarToken = (
  lineageKey: Uint8Array,
  epoch: bigint,
  operationId: Uint8Array,
  scalarOffset: number,
): ScopedToken => {
  if (scalarOffset < 0 || scalarOffset > 32_767) throw new TokenError("malformedToken");
  const operation = identityToken(lineageKey, epoch, "operation", operationId);
  return token(
    "cs1_",
    concat(
      new Uint8Array(operation.bytes),
      Uint8Array.of((scalarOffset >>> 8) & 0xff, scalarOffset & 0xff),
    ),
  );
};

/** A group identity, which names an authored atomic unit rather than a place inside one. */
export const groupToken = (
  lineageKey: Uint8Array,
  epoch: bigint,
  groupId: Uint8Array,
): ScopedToken => {
  if (lineageKey.length !== LINEAGE_KEY_BYTES || groupId.length !== GROUP_ID_BYTES) {
    throw new TokenError("malformedToken");
  }
  return token(
    "cg1_",
    concat(GROUP_MAGIC, Uint8Array.of(VERSION), lineageKey, u64(epoch), groupId),
  );
};

export type TokenScope = {
  readonly lineageKey: Uint8Array;
  readonly epoch: bigint;
};

/**
 * Reparses a token and checks it against the scope that is being asked to resolve it.
 *
 * Every argument is reparsed rather than trusted, because a token is a value an application has
 * held, cloned, and possibly persisted. Order matters: a token from another field is a scope
 * mismatch whatever epoch it names, and a token from a superseded generation is stale rather than
 * unknown — a restore keeps the underlying identity while retiring the wrappers that named it.
 */
export const readIdentityToken = (
  candidate: ArrayBuffer,
  scope: TokenScope,
  expected: IdentityKind,
): Uint8Array => {
  const bytes = new Uint8Array(candidate.slice(0));
  const fixed = IDENTITY_MAGIC.length + 2 + LINEAGE_KEY_BYTES + 8;
  if (bytes.length !== fixed + OPERATION_ID_BYTES) throw new TokenError("malformedToken");
  if (IDENTITY_MAGIC.some((byte, index) => bytes[index] !== byte)) {
    throw new TokenError("malformedToken");
  }
  if (bytes[IDENTITY_MAGIC.length] !== VERSION) throw new TokenError("malformedToken");

  const lineage = bytes.subarray(
    IDENTITY_MAGIC.length + 2,
    IDENTITY_MAGIC.length + 2 + LINEAGE_KEY_BYTES,
  );
  if (hex(lineage) !== hex(scope.lineageKey)) throw new TokenError("scopeMismatch");

  const tag = bytes[IDENTITY_MAGIC.length + 1]!;
  const kind = IDENTITY_KINDS[tag - 1];
  if (kind === undefined) throw new TokenError("malformedToken");
  if (kind !== expected) throw new TokenError("wrongIdentityKind");

  let epoch = 0n;
  for (const byte of bytes.subarray(IDENTITY_MAGIC.length + 2 + LINEAGE_KEY_BYTES, fixed)) {
    epoch = (epoch << 8n) | BigInt(byte);
  }
  if (epoch !== scope.epoch) throw new TokenError("staleEpoch");

  return bytes.subarray(fixed);
};

/**
 * Reparses a group token and checks it against the state being asked to resolve it.
 *
 * A group token differs from an identity token in the last check: an identity is resolved by the
 * container that owns it, while a group is resolved against membership in the current restored
 * state. A well-formed, in-scope token naming a group this state does not hold is `unknownGroup` —
 * a forged or mistaken reference, not a scope error and not a stale one.
 *
 * Membership is checked last, after field and epoch. A token from a superseded generation is stale
 * whether or not the group it names still exists, and reporting it as unknown would tell an
 * application its group was gone when a restore had merely retired the wrapper.
 */
export const readGroupToken = (
  candidate: ArrayBuffer,
  scope: TokenScope,
  isMember: (groupId: Uint8Array) => boolean,
): Uint8Array => {
  const bytes = new Uint8Array(candidate.slice(0));
  const fixed = GROUP_MAGIC.length + 1 + LINEAGE_KEY_BYTES + 8;
  if (bytes.length !== fixed + GROUP_ID_BYTES) throw new TokenError("malformedToken");
  if (GROUP_MAGIC.some((byte, index) => bytes[index] !== byte)) {
    throw new TokenError("malformedToken");
  }
  if (bytes[GROUP_MAGIC.length] !== VERSION) throw new TokenError("malformedToken");

  const lineage = bytes.subarray(
    GROUP_MAGIC.length + 1,
    GROUP_MAGIC.length + 1 + LINEAGE_KEY_BYTES,
  );
  if (hex(lineage) !== hex(scope.lineageKey)) throw new TokenError("scopeMismatch");

  let epoch = 0n;
  for (const byte of bytes.subarray(GROUP_MAGIC.length + 1 + LINEAGE_KEY_BYTES, fixed)) {
    epoch = (epoch << 8n) | BigInt(byte);
  }
  if (epoch !== scope.epoch) throw new TokenError("staleEpoch");

  const groupId = bytes.subarray(fixed);
  if (!isMember(groupId)) throw new TokenError("unknownGroup");
  return groupId;
};

export { fromHex, base64url };
