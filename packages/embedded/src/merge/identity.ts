import { Hasher, Hex } from "../lib/digest";
import { Domain } from "../lib/domain";

export const ACTOR_BYTES = 16;

export type IdentityRejection = "invalidLength" | "zeroActor" | "nonCanonicalText" | "outOfRange";

export class IdentityError extends Error {
  readonly code: IdentityRejection;

  constructor(code: IdentityRejection) {
    super(code);
    this.code = code;
  }
}

const fail = (code: IdentityRejection): never => {
  throw new IdentityError(code);
};

/** Lowercase hex only: two spellings of one identity would be two index keys for one thing. */
export const unhex = (text: string): Uint8Array => Hex.decode(text) ?? fail("nonCanonicalText");

/**
 * Bytes as a byte string, each character one byte: how an id or digest is held inside the system,
 * so a map can key by it and it compares as its bytes do.
 */
export const binary = (bytes: Uint8Array): string => {
  let out = "";
  for (let at = 0; at < bytes.length; at += 4096)
    out += String.fromCharCode(...bytes.subarray(at, at + 4096));
  return out;
};

/** A byte string's bytes. */
export const unbinary = (text: string): Uint8Array<ArrayBuffer> => {
  const out = new Uint8Array(text.length);
  for (let at = 0; at < text.length; at += 1) out[at] = text.charCodeAt(at);
  return out;
};

/** A byte string as the `ArrayBuffer` a Convex `v.bytes()` field holds. */
export const buffer = (text: string): ArrayBuffer => unbinary(text).buffer;

/** The byte string an `ArrayBuffer` holds. */
export const unbuffer = (bytes: ArrayBuffer): string => binary(new Uint8Array(bytes));

export const concat = (...parts: readonly Uint8Array[]): Uint8Array<ArrayBuffer> => {
  const output = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    output.set(part, at);
    at += part.length;
  }
  return output;
};

/** Whether two `v.bytes()` values hold the same bytes. */
export const sameBytes = (left: ArrayBuffer, right: ArrayBuffer): boolean =>
  compareBytes(new Uint8Array(left), new Uint8Array(right)) === 0;

export const compareBytes = (left: Uint8Array, right: Uint8Array): number => {
  for (const [index, byte] of left.entries()) {
    const other = right[index];
    if (other === undefined) break;
    if (byte !== other) return byte - other;
  }
  return left.length - right.length;
};

/** `value`'s UTF-8, refused when it is not well-formed text. */
const framedText = (value: string): Uint8Array => {
  if (typeof value !== "string") fail("invalidLength");
  const bytes = new TextEncoder().encode(value);
  if (new TextDecoder().decode(bytes) !== value) fail("invalidLength");
  return bytes;
};

/** The keys that scope a field's history: who authored it and which row it belongs to. */
export function identityKey(tokenIdentifier: string): string {
  const hasher = new Hasher(Domain.AUTHENTICATED_IDENTITY).bytes(framedText(tokenIdentifier));
  return `ik_${Hex.encode(hasher.finish())}`;
}

export function identityKeyOf(identity: { tokenIdentifier: string } | null): string {
  return identity === null
    ? `ik_${Hex.encode(new Hasher(Domain.UNAUTHENTICATED_IDENTITY).finish())}`
    : identityKey(identity.tokenIdentifier);
}

export function provisionalKey(
  identityKeyRaw: Uint8Array,
  mutationId: string,
  insertOrdinal: number,
  table: string,
  field: string,
): string {
  if (identityKeyRaw.length !== 32) fail("invalidLength");
  if (!Number.isInteger(insertOrdinal) || insertOrdinal < 0 || insertOrdinal > 0xffffffff)
    fail("outOfRange");
  const ordinal = new Uint8Array(4);
  new DataView(ordinal.buffer).setUint32(0, insertOrdinal);
  const hasher = new Hasher(Domain.PROVISIONAL_FIELD_LINEAGE)
    .fixed(identityKeyRaw)
    .bytes(framedText(mutationId))
    .fixed(ordinal)
    .bytes(framedText(table))
    .bytes(framedText(field));
  return `pf_${Hex.encode(hasher.finish())}`;
}

export function lineageKeyBytes(kind: number, body: Uint8Array): Uint8Array {
  if (kind !== 0 && kind !== 1) fail("outOfRange");
  return new Hasher(Domain.FIELD_LINEAGE_KEY).fixed(Uint8Array.of(kind)).bytes(body).finish();
}

/** A text part of a lineage body: its length as a big-endian u32, then its UTF-8. */
const framed = (value: string): Uint8Array => {
  const bytes = framedText(value);
  const length = new Uint8Array(4);
  new DataView(length.buffer).setUint32(0, bytes.length);
  return concat(length, bytes);
};

/** A field's lineage key, as a byte string. */
export function lineageKey(
  lineage:
    | { kind: "final"; table: string; rowId: string; field: string }
    | { kind: "provisional"; digest: Uint8Array },
): string {
  if (lineage.kind === "provisional") {
    if (lineage.digest.length !== 32) fail("invalidLength");
    return binary(lineageKeyBytes(1, lineage.digest));
  }
  return binary(
    lineageKeyBytes(0, concat(framed(lineage.table), framed(lineage.rowId), framed(lineage.field))),
  );
}

/**
 * The reserved actor for the deterministic seed group, as a byte string.
 *
 * A field can hold a plain value written before it became collaborative. The first edit seeds that
 * value under this fixed actor so every device produces byte-identical seed bytes and the merge
 * dedups them; a per-device actor would make one seed per device.
 */
export const SEED_ACTOR = binary(unhex("73656564000000000000000000000001"));

const HOSTED_ACTOR_PREFIX = "host";

/**
 * The hosted writer of one field: the actor a job or bot authors under, since it has no device.
 * It is derived from the field address, so every job on a field shares one actor and one context
 * leaf. Its first four bytes spell `host` and its UUID version nibble is zero, so no UUIDv4 a
 * device draws is ever a hosted writer.
 */
export function hostedWriter(at: { table: string; rowId: string; field: string }): string {
  const digest = new Hasher(Domain.HOSTED_WRITER)
    .bytes(framedText(at.table))
    .bytes(framedText(at.rowId))
    .bytes(framedText(at.field))
    .finish();
  const actor = concat(unbinary(HOSTED_ACTOR_PREFIX), digest.subarray(0, ACTOR_BYTES - 4));
  actor[6] = 0;
  return binary(actor);
}

/**
 * The effect a hosted writer's group lands as, named by the group: a digest under its own domain,
 * as wide as a device's effect id, which digests the device's commit under another.
 */
export const hostedEffect = (group: string): ArrayBuffer =>
  new Hasher(Domain.HOSTED_EFFECT).fixed(unbinary(group)).finish().slice().buffer;

/** The actor when it lies in the hosted writer namespace, else `undefined`. */
export function hostedActor(actorId: string): string | undefined {
  return actorId.startsWith(HOSTED_ACTOR_PREFIX) && actorId.charCodeAt(6) >> 4 === 0
    ? actorId
    : undefined;
}

/** The group `actor` wrote at `counter`: the actor's bytes and the counter's eight. */
export const groupAt = (actor: string, counter: bigint): string => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, counter, false);
  return actor + binary(bytes);
};

/** The actor a group's id names. */
export const groupActor = (group: string): string => group.slice(0, ACTOR_BYTES);

/** The counter a group's id names. */
export const groupCounter = (group: string): bigint =>
  new DataView(unbinary(group.slice(ACTOR_BYTES, ACTOR_BYTES + 8)).buffer).getBigUint64(0, false);
