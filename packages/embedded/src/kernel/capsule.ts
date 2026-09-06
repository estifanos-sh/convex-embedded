/**
 * The normalized capsule: what one settled group durably becomes.
 *
 * The kernel keeps no table of authored group bodies — the local outbox owns those until a terminal
 * receipt lands (`law:crdt-no-hosted-source-bodies`). What the host retains instead is this: the
 * group's identity, its terminal disposition, and the normalized records its operations reduced to.
 * A rejected group still has one, with no delta, so its refusal is as durable as an application.
 */

import { ByteReader, Refusal, refuse } from "./value.js";
import { concat, hex } from "./identity.js";

const DOMAIN = "convex-crdt/normalized-capsule/v1\0";
const LINEAGE_KEY_BYTES = 32;
const GROUP_ID_BYTES = 24;

const DELTA_NONE = 0x00;
const DELTA_ORDINARY = 0x01;
const DELTA_VISIBILITY = 0x02;

/** Normalized record tags are their own range, disjoint from the authored operation tags. */
const NORMALIZED_TAG_MIN = 0x80;
const NORMALIZED_TAG_MAX = 0x91;
/** A group carries 1..256 operations, so an ordinary capsule carries that many frames. */
const MAX_FRAMES = 256;

/** Codec-one bounds, all metered per group rather than per record. */
const LIMITS = {
  ownerPathBytesPerGroup: 65_536,
  normalizedCapsuleBytes: 589_824,
  referencedIdsPerOperation: 4_096,
  referencedIdsPerGroup: 8_192,
  valueNesting: 16,
  arrayItems: 8_192,
  objectEntries: 1_024,
  keyUtf8Bytes: 1_024,
} as const;

/** `NodeRef` family five: a capsule is content-addressed like every other immutable node. */
const CAPSULE_FAMILY = 5;
const CODEC = 1;

export type CapsuleDelta = "none" | "ordinary" | "visibility";

export type Capsule = {
  readonly fieldLineageKeyHex: string;
  readonly epoch: string;
  readonly groupIdHex: string;
  readonly delta: CapsuleDelta;
  readonly recordTags: readonly string[];
  readonly ownerPathBytes: number;
  readonly canonicalLength: number;
  readonly rootHashHex: string;
};

export type CapsuleResult =
  | ({ readonly status: "valid" } & Capsule)
  | { readonly status: "rejected"; readonly code: string };

const encoder = new TextEncoder();

const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);

const sha256 = async (bytes: Uint8Array): Promise<Uint8Array> => {
  const subtle = (globalThis.crypto as Crypto | undefined)?.subtle;
  if (subtle === undefined) {
    throw new Error("the CRDT kernel requires crypto.subtle.digest for SHA-256");
  }
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await subtle.digest("SHA-256", copy as ArrayBuffer));
};

/** A node's identity is its family, codec, length, and bytes — never a physical row id. */
export const nodeContentHash = async (
  family: number,
  codec: number,
  canonical: Uint8Array,
): Promise<string> =>
  hex(
    await sha256(
      concat(
        encoder.encode("convex-crdt/node-content/v1\0"),
        Uint8Array.of(family),
        Uint8Array.of((codec >>> 8) & 0xff, codec & 0xff),
        u32(canonical.length),
        canonical,
      ),
    ),
  );


const decoder = new TextDecoder("utf-8", { fatal: true });

/**
 * A reader over one normalized record, carrying the per-group meters with it.
 *
 * Identities are read at fixed widths and checked as they are read: a zero actor is refused
 * wherever it appears, and a scalar offset above the v1 ceiling is refused at the field that
 * carries it rather than at some later use.
 */
class RecordReader {
  #at = 0;

  constructor(
    private readonly bytes: Uint8Array,
    private readonly meters: { referencedIds: number; ownerPathBytes: number },
  ) {}

  get cursor(): number {
    return this.#at;
  }

  get exhausted(): boolean {
    return this.#at >= this.bytes.length;
  }

  byte(): number {
    if (this.#at >= this.bytes.length) refuse("truncated");
    return this.bytes[this.#at++]!;
  }

  take(count: number): Uint8Array {
    if (this.#at + count > this.bytes.length) refuse("truncated");
    const slice = this.bytes.slice(this.#at, this.#at + count);
    this.#at += count;
    return slice;
  }

  vu32(): number {
    let value = 0;
    let shift = 0;
    for (;;) {
      const byte = this.byte();
      value |= (byte & 0x7f) << shift;
      if ((byte & 0x80) === 0) {
        if (shift > 0 && byte === 0) refuse("nonCanonical");
        return value >>> 0;
      }
      shift += 7;
      if (shift > 28) refuse("nonCanonical");
    }
  }

  string(maximum?: number): Uint8Array {
    const length = this.vu32();
    if (maximum !== undefined && length > maximum) refuse("limitExceeded");
    const bytes = this.take(length);
    try {
      decoder.decode(bytes);
    } catch {
      refuse("invalidUtf8");
    }
    return bytes;
  }

  fixed(width: 24 | 25 | 27): Uint8Array {
    const value = this.take(width);
    if (value.subarray(0, 16).every((byte) => byte === 0)) refuse("zeroActor");
    if (width === 27 && ((value[25]! << 8) + value[26]!) >= 32_768) refuse("nonCanonical");
    return value;
  }

  nullable(width: 25 | 27): void {
    const marker = this.byte();
    if (marker === 0) return;
    if (marker !== 1) refuse("nonCanonical");
    this.fixed(width);
  }

  /** Root or one dynamic container, exactly as an authored address is spelled. */
  address(): void {
    const tag = this.byte();
    if (tag === 0) return;
    if (tag !== 1) refuse("unknownTag");
    this.fixed(25);
  }

  bigint(): void {
    const descriptor = this.byte();
    if (descriptor === 0) return;
    if (descriptor === 0x80 || (descriptor > 0x20 && (descriptor < 0x81 || descriptor > 0xa0))) {
      refuse("nonCanonical");
    }
    const length = descriptor >= 0x81 ? descriptor - 0x80 : descriptor;
    if (this.take(length)[0] === 0) refuse("nonCanonical");
  }

  value(depth = 0): void {
    const tag = this.byte();
    switch (tag) {
      case 0:
      case 1:
      case 2:
        return;
      case 3:
        this.string();
        return;
      case 4:
        this.bigint();
        return;
      case 5:
        this.take(8);
        return;
      case 6:
        this.take(this.vu32());
        return;
      case 7:
        this.fixed(25);
        return;
      case 8: {
        if (depth >= LIMITS.valueNesting) refuse("limitExceeded");
        const count = this.vu32();
        if (count > LIMITS.arrayItems) refuse("limitExceeded");
        for (let index = 0; index < count; index += 1) this.value(depth + 1);
        return;
      }
      case 9: {
        if (depth >= LIMITS.valueNesting) refuse("limitExceeded");
        const count = this.vu32();
        if (count > LIMITS.objectEntries) refuse("limitExceeded");
        let prior: Uint8Array | undefined;
        for (let index = 0; index < count; index += 1) {
          const key = this.string(LIMITS.keyUtf8Bytes);
          if (prior !== undefined && compareBytes(prior, key) >= 0) refuse("nonCanonical");
          prior = key;
          this.value(depth + 1);
        }
        return;
      }
      default:
        refuse("unknownTag");
    }
  }

  /** A strictly increasing run: duplicates and disorder are two spellings of one set. */
  idSet(width: 25 | 27): void {
    const count = this.vu32();
    if (count > LIMITS.referencedIdsPerOperation) refuse("limitExceeded");
    this.meters.referencedIds += count;
    if (this.meters.referencedIds > LIMITS.referencedIdsPerGroup) refuse("limitExceeded");
    let prior: Uint8Array | undefined;
    for (let index = 0; index < count; index += 1) {
      const value = this.fixed(width);
      if (prior !== undefined && compareBytes(prior, value) >= 0) refuse("nonCanonical");
      prior = value;
    }
  }

  /** A mark boundary is absolute, or one historical anchor. */
  boundary(): void {
    const tag = this.byte();
    if (tag <= 1) return;
    if (tag <= 3) {
      this.fixed(27);
      return;
    }
    refuse("unknownTag");
  }
}

const compareBytes = (left: Uint8Array, right: Uint8Array): number => {
  const shared = Math.min(left.length, right.length);
  for (let index = 0; index < shared; index += 1) {
    if (left[index] !== right[index]) return left[index]! - right[index]!;
  }
  return left.length - right.length;
};

/** One normalized record. A frame's own suffix is never ignored: each record owns its whole frame. */
const readRecord = (
  frame: Uint8Array,
  meters: { referencedIds: number; ownerPathBytes: number },
): { tag: number; ownerOrdinal?: number } => {
  const reader = new RecordReader(frame, meters);
  let ownerOrdinal: number | undefined;
  const tag = reader.byte();
  if (tag < NORMALIZED_TAG_MIN || tag > NORMALIZED_TAG_MAX) refuse("unknownTag");
  switch (tag) {
    case 0x80:
      break;
    case 0x81: {
      if (reader.byte() > 6) refuse("unknownTag");
      ownerOrdinal = reader.byte();
      const pathStart = reader.cursor;
      const count = reader.vu32();
      if (count > LIMITS.valueNesting) refuse("limitExceeded");
      for (let index = 0; index < count; index += 1) {
        const segment = reader.byte();
        if (segment === 0) reader.string(LIMITS.keyUtf8Bytes);
        else if (segment === 1) reader.vu32();
        else refuse("unknownTag");
      }
      // Metered across the group: one deep path repeated in many records is what the bound guards.
      meters.ownerPathBytes += reader.cursor - pathStart;
      if (meters.ownerPathBytes > LIMITS.ownerPathBytesPerGroup) refuse("limitExceeded");
      break;
    }
    case 0x82:
    case 0x84:
      reader.address();
      reader.value();
      break;
    case 0x83:
      reader.address();
      reader.bigint();
      break;
    case 0x85:
      reader.address();
      reader.value();
      reader.idSet(25);
      break;
    case 0x86:
      reader.address();
      reader.string(LIMITS.keyUtf8Bytes);
      reader.value();
      break;
    case 0x87:
      reader.address();
      reader.string(LIMITS.keyUtf8Bytes);
      reader.idSet(25);
      break;
    case 0x88:
      reader.address();
      reader.nullable(25);
      reader.value();
      break;
    case 0x89:
      reader.address();
      reader.fixed(25);
      reader.nullable(25);
      break;
    case 0x8a:
    case 0x91:
      reader.address();
      reader.fixed(25);
      break;
    case 0x8b:
      reader.address();
      reader.nullable(27);
      if (reader.string().length === 0) refuse("nonCanonical");
      break;
    case 0x8c:
      reader.address();
      reader.idSet(27);
      break;
    case 0x8d:
    case 0x8e:
      reader.address();
      // Two affinity bits and no third spelling; the upper bits are reserved, not free.
      if (reader.byte() > 3) refuse("unknownTag");
      reader.boundary();
      reader.boundary();
      reader.idSet(27);
      reader.string(LIMITS.keyUtf8Bytes);
      if (tag === 0x8d) reader.value();
      break;
    case 0x8f:
      reader.address();
      reader.nullable(25);
      reader.nullable(25);
      reader.value();
      break;
    case 0x90:
      reader.address();
      reader.fixed(25);
      reader.nullable(25);
      reader.nullable(25);
      break;
    default:
      refuse("unknownTag");
  }
  if (!reader.exhausted) refuse("trailingBytes");
  return ownerOrdinal === undefined ? { tag } : { tag, ownerOrdinal };
};

/**
 * Decodes one capsule and verifies it against the reference that named it.
 *
 * The reference is checked rather than trusted: a node is its family, codec, length, and digest, so
 * bytes that do not reproduce all four are not the node the caller asked for — whatever row they
 * were found in.
 */
export async function decodeCapsule(
  bytes: Uint8Array,
  expected?: { family: string; codec: number; canonicalLength: number; rootHashHex: string },
): Promise<CapsuleResult> {
  try {
    if (bytes.length > LIMITS.normalizedCapsuleBytes) refuse("limitExceeded");
    if (expected !== undefined) {
      if (expected.family !== "capsule" || expected.codec !== CODEC) refuse("semanticMismatch");
      if (expected.canonicalLength !== bytes.length) refuse("lengthMismatch");
      if (expected.rootHashHex !== (await nodeContentHash(CAPSULE_FAMILY, CODEC, bytes))) {
        refuse("digestMismatch");
      }
    }
    const meters = { referencedIds: 0, ownerPathBytes: 0 };
    const reader = new ByteReader(bytes);
    const domain = reader.take(DOMAIN.length);
    if (hex(domain) !== hex(encoder.encode(DOMAIN))) refuse("nonCanonical");

    const lineageKey = reader.take(LINEAGE_KEY_BYTES);
    const epoch = reader.take(8).reduce((value, byte) => (value << 8n) | BigInt(byte), 0n);
    const groupId = reader.take(GROUP_ID_BYTES);

    const tag = reader.byte();
    const recordTags: string[] = [];
    const owners: { at: number; names: number }[] = [];
    let delta: CapsuleDelta;

    if (tag === DELTA_NONE) {
      delta = "none";
    } else if (tag === DELTA_VISIBILITY) {
      delta = "visibility";
      // One target and one decision: a control group says exactly this and nothing else.
      reader.take(GROUP_ID_BYTES);
      const visible = reader.byte();
      if (visible > 0x01) refuse("nonCanonical");
    } else if (tag === DELTA_ORDINARY) {
      delta = "ordinary";
      const frames = reader.byte();
      // Counted before any frame is read, so an over-large count is reported as the bound it broke
      // rather than as the truncation that reading it would cause.
      if (frames === 0) refuse("nonCanonical");
      if (frames > MAX_FRAMES) refuse("limitExceeded");
      for (let index = 0; index < frames; index += 1) {
        const length = reader.vu32();
        if (length === 0) refuse("nonCanonical");
        // Decoded, not merely tagged: an authored tag or a record's own trailing byte is refused
        // here, so source bytes can never masquerade as a settled fact.
        const record = readRecord(reader.take(length), meters);
        recordTags.push(`0x${record.tag.toString(16)}`);
        if (record.ownerOrdinal !== undefined) owners.push({ at: index, names: record.ownerOrdinal });
      }
    } else {
      refuse("unknownTag");
      delta = "none";
    }

    if (!reader.exhausted) refuse("trailingBytes");
    for (const owner of owners) {
      // A container is owned by the value-bearing frame that publishes it, and that frame comes
      // after the create. An owner naming its own frame or an earlier one describes a publication
      // that had already happened, which is a different container's history.
      if (owner.names <= owner.at) refuse("nonCanonical");
      if (owner.names >= recordTags.length) refuse("nonCanonical");
    }

    return {
      status: "valid",
      fieldLineageKeyHex: hex(lineageKey),
      epoch: epoch.toString(10),
      groupIdHex: hex(groupId),
      delta,
      recordTags,
      ownerPathBytes: meters.ownerPathBytes,
      canonicalLength: bytes.length,
      rootHashHex: await nodeContentHash(CAPSULE_FAMILY, CODEC, bytes),
    };
  } catch (error) {
    if (error instanceof Refusal) return { status: "rejected", code: error.code };
    throw error;
  }
}

