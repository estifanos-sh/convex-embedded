import { sha256 } from "../../../src/merge/hash.js";
import * as domain from "./domain.js";
import {
  ACTOR_BYTES,
  IdentityError,
  hex,
  concat,
  type IdentityRejection,
} from "../../../src/merge/identity.js";

const fail = (code: IdentityRejection): never => {
  throw new IdentityError(code);
};

export const GROUP_ID_BYTES = ACTOR_BYTES + 8;

export const OPERATION_ID_BYTES = GROUP_ID_BYTES + 1;

/** A scalar offset is a `u16` whose protocol maximum is 32,767, so one insertion tops out there. */
export const MAX_SCALAR_OFFSET = 32_767;

const encoder = new TextEncoder();

export const u32be = (value: number): Uint8Array =>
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
export const actorText = (actor: Uint8Array): string => `a_${hex(requireActor(actor))}`;

export const groupText = (group: Uint8Array): string => {
  if (group.length !== GROUP_ID_BYTES) fail("invalidLength");
  return `g_${hex(group.subarray(0, ACTOR_BYTES))}_${hex(group.subarray(ACTOR_BYTES))}`;
};

export const operationText = (operation: Uint8Array): string => {
  if (operation.length !== OPERATION_ID_BYTES) fail("invalidLength");
  return `o_${hex(operation.subarray(0, ACTOR_BYTES))}_${hex(
    operation.subarray(ACTOR_BYTES, GROUP_ID_BYTES),
  )}_${hex(operation.subarray(GROUP_ID_BYTES))}`;
};

/**
 * The exact-retry equality for one authored group: its canonical length and digest together.
 *
 * Length is hashed alongside the bytes so two different groups cannot collide by one being a
 * prefix of the other's framing.
 */
export const groupFingerprint = async (canonical: Uint8Array): Promise<string> =>
  hex(await sha256(concat(domain.GROUP_FINGERPRINT, u32be(canonical.length), canonical)));

/**
 * The immutable owner of a hosted group settlement: an authenticated principal and a stable replay
 * id. Transport facts — client id, request id, the mutation row — are deliberately absent, because
 * a retry of the same authored work is the same owner however it was carried.
 */
export const outerOwner = async (identityKeyRaw: Uint8Array, replayId: string): Promise<string> => {
  if (identityKeyRaw.length !== 32) fail("invalidLength");
  const utf8 = encoder.encode(replayId);
  const raw = await sha256(concat(domain.OUTER_OWNER, identityKeyRaw, u32be(utf8.length), utf8));
  return `oo_${hex(raw)}`;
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
