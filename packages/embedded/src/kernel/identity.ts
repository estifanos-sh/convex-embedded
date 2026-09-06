/**
 * Causal identity: actors, groups, operations, scalars, and the digests derived from them.
 *
 * Every width here is fixed by `law:crdt-identity-v1` and none of them may widen without a new
 * protocol version, because these bytes are compared, ordered, and hashed by every party. The text
 * spellings exist for indexes and diagnostics; the bytes are the identity.
 */

export const ACTOR_BYTES = 16;
export const GROUP_ID_BYTES = ACTOR_BYTES + 8;
export const OPERATION_ID_BYTES = GROUP_ID_BYTES + 1;
export const SCALAR_ID_BYTES = OPERATION_ID_BYTES + 2;
/** A scalar offset is a `u16` whose v1 maximum is 32,767, so one insertion tops out there. */
export const MAX_SCALAR_OFFSET = 32_767;

export type IdentityRejection = "invalidLength" | "zeroActor" | "nonCanonicalText" | "outOfRange";

export class IdentityError extends Error {
  constructor(readonly code: IdentityRejection) {
    super(code);
  }
}

const fail = (code: IdentityRejection): never => {
  throw new IdentityError(code);
};

const encoder = new TextEncoder();

export const hex = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

export const fromHex = (text: string): Uint8Array => {
  // Lowercase only: two spellings of one identity would be two index keys for one thing.
  if (!/^(?:[0-9a-f]{2})*$/.test(text)) fail("nonCanonicalText");
  return Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));
};

const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);

const u64 = (value: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  for (let index = 7; index >= 0; index -= 1) {
    out[index] = Number(value & 0xffn);
    value >>= 8n;
  }
  return out;
};

const u16 = (value: number): Uint8Array => Uint8Array.of((value >>> 8) & 0xff, value & 0xff);

export const concat = (...parts: readonly Uint8Array[]): Uint8Array => {
  const output = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    output.set(part, at);
    at += part.length;
  }
  return output;
};

/** An actor is 16 random bytes and cannot be all zero; minting fails closed rather than reusing. */
export const requireActor = (actor: Uint8Array): Uint8Array => {
  if (actor.length !== ACTOR_BYTES) fail("invalidLength");
  if (actor.every((byte) => byte === 0)) fail("zeroActor");
  return actor;
};

export const groupId = (actor: Uint8Array, counter: bigint): Uint8Array =>
  concat(requireActor(actor), u64(counter));

export const operationId = (group: Uint8Array, ordinal: number): Uint8Array => {
  if (group.length !== GROUP_ID_BYTES) fail("invalidLength");
  if (!Number.isInteger(ordinal) || ordinal < 0 || ordinal > 0xff) fail("outOfRange");
  return concat(group, Uint8Array.of(ordinal));
};

export const scalarId = (operation: Uint8Array, offset: number): Uint8Array => {
  if (operation.length !== OPERATION_ID_BYTES) fail("invalidLength");
  if (!Number.isInteger(offset) || offset < 0 || offset > MAX_SCALAR_OFFSET) fail("outOfRange");
  return concat(operation, u16(offset));
};

/** Text spellings separate each component, so a reader can see where one ends and the next begins. */
export const actorText = (actor: Uint8Array): string => `a1_${hex(requireActor(actor))}`;

export const groupText = (group: Uint8Array): string => {
  if (group.length !== GROUP_ID_BYTES) fail("invalidLength");
  return `g1_${hex(group.subarray(0, ACTOR_BYTES))}_${hex(group.subarray(ACTOR_BYTES))}`;
};

export const operationText = (operation: Uint8Array): string => {
  if (operation.length !== OPERATION_ID_BYTES) fail("invalidLength");
  return `o1_${hex(operation.subarray(0, ACTOR_BYTES))}_${hex(
    operation.subarray(ACTOR_BYTES, GROUP_ID_BYTES),
  )}_${hex(operation.subarray(GROUP_ID_BYTES))}`;
};

const digest = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

const domain = (text: string): Uint8Array => encoder.encode(`${text}\0`);

/**
 * The exact-retry equality for one authored group: its canonical length and digest together.
 *
 * Length is hashed alongside the bytes so two different groups cannot collide by one being a
 * prefix of the other's framing.
 */
export const groupFingerprint = async (canonical: Uint8Array): Promise<string> =>
  hex(
    await digest(
      concat(domain("convex-crdt/group-fingerprint/v1"), u32(canonical.length), canonical),
    ),
  );

/**
 * One v1 principal, derived from the current authenticated identity and never from a caller.
 *
 * Equal token identifiers name one principal; a changed provider subject intentionally names
 * another, which is why the whole identifier is hashed rather than some part of it.
 */
export const identityKey = async (tokenIdentifier: string): Promise<string> => {
  const utf8 = encoder.encode(tokenIdentifier);
  const raw = await digest(
    concat(domain("convex-crdt/authenticated-identity/v1"), u32(utf8.length), utf8),
  );
  return `ik1_${hex(raw)}`;
};

/**
 * The immutable owner of a hosted group settlement: an authenticated principal and a stable replay
 * id. Transport facts — client id, request id, the mutation row — are deliberately absent, because
 * a retry of the same authored work is the same owner however it was carried.
 */
export const outerOwner = async (
  identityKeyRaw: Uint8Array,
  replayId: string,
): Promise<string> => {
  if (identityKeyRaw.length !== 32) fail("invalidLength");
  const utf8 = encoder.encode(replayId);
  const raw = await digest(
    concat(domain("convex-crdt/outer-owner/v1"), identityKeyRaw, u32(utf8.length), utf8),
  );
  return `oo1_${hex(raw)}`;
};

/**
 * The alias a field gets when its row is created by the very mutation authoring it.
 *
 * The hosted row id cannot be known before the handler runs, so the alias is derived from what the
 * client already fixed: who, which mutation, which insert within it, and which field. Changing any
 * of those authors a different lineage rather than retrying this one.
 */
export const provisionalLineage = async (
  identityKeyRaw: Uint8Array,
  mutationId: string,
  insertOrdinal: number,
  table: string,
  field: string,
): Promise<string> => {
  if (identityKeyRaw.length !== 32) fail("invalidLength");
  const mutation = encoder.encode(mutationId);
  const tableBytes = encoder.encode(table);
  const fieldBytes = encoder.encode(field);
  const raw = await digest(
    concat(
      domain("convex-crdt/provisional-field-lineage/v1"),
      identityKeyRaw,
      u32(mutation.length),
      mutation,
      u32(insertOrdinal),
      u32(tableBytes.length),
      tableBytes,
      u32(fieldBytes.length),
      fieldBytes,
    ),
  );
  return `pf1_${hex(raw)}`;
};

/** Raw byte order is the identity order; no decimal reading of a counter substitutes for it. */
export const compareIdentity = (left: Uint8Array, right: Uint8Array): number => {
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    if (left[index] !== right[index]) return left[index]! - right[index]!;
  }
  return left.length - right.length;
};
