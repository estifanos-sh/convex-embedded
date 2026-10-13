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

export const concat = (...parts: readonly Uint8Array[]): Uint8Array<ArrayBuffer> => {
  const output = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let at = 0;
  for (const part of parts) {
    output.set(part, at);
    at += part.length;
  }
  return output;
};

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

/**
 * The reserved actor for the deterministic seed group, as a byte string.
 *
 * A field can hold a plain value written before it became collaborative. The first edit seeds that
 * value under this fixed actor so every device produces byte-identical seed bytes and the merge
 * dedups them; a per-device actor would make one seed per device.
 */
export const SEED_ACTOR = binary(unhex("73656564000000000000000000000001"));

/** The group `actor` wrote at `counter`: the actor's bytes and the counter's eight. */
export const groupAt = (actor: string, counter: bigint): string => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, counter, false);
  return actor + binary(bytes);
};
