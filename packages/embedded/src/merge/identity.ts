import { sha256 } from "./hash";
import * as domain from "./domain";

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

export const hex = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

export const unhex = (text: string): Uint8Array => {
  // Lowercase only: two spellings of one identity would be two index keys for one thing.
  if (!/^(?:[0-9a-f]{2})*$/.test(text)) fail("nonCanonicalText");
  return Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));
};

export const concat = (...parts: readonly Uint8Array[]): Uint8Array => {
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

const framedText = (value: string, maximum: number): Uint8Array => {
  if (typeof value !== "string") fail("invalidLength");
  const bytes = new TextEncoder().encode(value);
  if (bytes.length > maximum || new TextDecoder().decode(bytes) !== value) fail("invalidLength");
  const length = new Uint8Array(4);
  new DataView(length.buffer).setUint32(0, bytes.length);
  return concat(length, bytes);
};

/** The keys that scope a field's history: who authored it and which row it belongs to. */
export const Lineage = {
  identityKey: async (tokenIdentifier: string): Promise<string> =>
    `ik_${hex(await sha256(concat(domain.AUTHENTICATED_IDENTITY, framedText(tokenIdentifier, 1024))))}`,

  identity: async (identity: { tokenIdentifier: string } | null): Promise<string> =>
    identity === null
      ? `ik_${hex(await sha256(domain.UNAUTHENTICATED_IDENTITY))}`
      : Lineage.identityKey(identity.tokenIdentifier),

  provisional: async (
    identityKeyRaw: Uint8Array,
    mutationId: string,
    insertOrdinal: number,
    table: string,
    field: string,
  ): Promise<string> => {
    if (identityKeyRaw.length !== 32) fail("invalidLength");
    if (!Number.isInteger(insertOrdinal) || insertOrdinal < 0 || insertOrdinal > 0xffffffff)
      fail("outOfRange");
    const ordinal = new Uint8Array(4);
    new DataView(ordinal.buffer).setUint32(0, insertOrdinal);
    return `pf_${hex(await sha256(concat(domain.PROVISIONAL_FIELD_LINEAGE, identityKeyRaw, framedText(mutationId, 128), ordinal, framedText(table, 128), framedText(field, 1024))))}`;
  },

  keyBytes: async (kind: number, body: Uint8Array): Promise<Uint8Array> => {
    if (kind !== 0 && kind !== 1) fail("outOfRange");
    const length = new Uint8Array(4);
    new DataView(length.buffer).setUint32(0, body.length);
    return await sha256(concat(domain.FIELD_LINEAGE_KEY, Uint8Array.of(kind), length, body));
  },

  key: async (
    lineage:
      | { kind: "final"; table: string; rowId: string; field: string }
      | { kind: "provisional"; digest: Uint8Array },
  ): Promise<string> => {
    if (lineage.kind === "provisional") {
      if (lineage.digest.length !== 32) fail("invalidLength");
      return hex(await Lineage.keyBytes(1, lineage.digest));
    }
    return hex(
      await Lineage.keyBytes(
        0,
        concat(
          framedText(lineage.table, 128),
          framedText(lineage.rowId, 128),
          framedText(lineage.field, 1024),
        ),
      ),
    );
  },
};

/**
 * The reserved actor for the deterministic seed group.
 *
 * A field can hold a plain value written before it became collaborative. The first edit seeds that
 * value under this fixed actor so every device produces byte-identical seed bytes and the merge
 * dedups them; a per-device actor would make one seed per device.
 */
export const SEED_ACTOR = "73656564000000000000000000000001";

const HOSTED_ACTOR_PREFIX = "686f7374";

/**
 * The hosted writer of one field epoch: the actor a job or bot authors under, since it has no
 * device. It is derived from the field address and epoch, so every job on a field shares one
 * actor and one context leaf. Its first four bytes spell `host` and its UUID version nibble is
 * zero, so no UUIDv4 a device draws is ever a hosted writer.
 */
export const HostedActor = {
  async of(at: { table: string; rowId: string; field: string }, epoch: number): Promise<string> {
    const epochBytes = new Uint8Array(8);
    new DataView(epochBytes.buffer).setBigUint64(0, BigInt(epoch));
    const digest = await sha256(
      concat(
        domain.HOSTED_WRITER,
        framedText(at.table, 128),
        framedText(at.rowId, 128),
        framedText(at.field, 1024),
        epochBytes,
      ),
    );
    const actor = concat(unhex(HOSTED_ACTOR_PREFIX), digest.subarray(0, ACTOR_BYTES - 4));
    actor[6] = 0;
    return hex(actor);
  },

  /** The actor when it lies in the hosted writer namespace, else `undefined`. */
  decode(actorId: string): string | undefined {
    return actorId.startsWith(HOSTED_ACTOR_PREFIX) && actorId.slice(12, 13) === "0"
      ? actorId
      : undefined;
  },
};
