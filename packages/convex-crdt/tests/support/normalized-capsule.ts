import { createHash } from "node:crypto";

export const NORMALIZED_CAPSULE_LIMITS = {
  operationsPerGroup: 256,
  ownerPathBytesPerGroup: 65_536,
  normalizedCapsuleBytes: 589_824,
  referencedIdsPerOperation: 4_096,
  referencedIdsPerGroup: 8_192,
  valueNesting: 16,
  arrayItems: 8_192,
  objectEntries: 1_024,
  mapAndObjectKeyUtf8Bytes: 1_024,
} as const;

export type CapsuleErrorCode =
  | "digestMismatch"
  | "invalidDomain"
  | "invalidUtf8"
  | "lengthMismatch"
  | "limitExceeded"
  | "nonCanonical"
  | "semanticMismatch"
  | "trailingBytes"
  | "truncated"
  | "unknownTag"
  | "zeroActor";

export type CapsuleNodeRef = {
  family: "capsule";
  codec: 1;
  canonicalLength: number;
  rootHashHex: string;
};

export type CapsuleOutcome =
  | {
      status: "valid";
      fieldLineageKeyHex: string;
      epoch: string;
      groupIdHex: string;
      delta: "none" | "ordinary" | "visibility";
      recordTags: string[];
      ownerPathBytes: number;
      canonicalLength: number;
      rootHashHex: string;
    }
  | { status: "rejected"; code: CapsuleErrorCode; meter?: string };

class CapsuleError extends Error {
  constructor(
    readonly code: CapsuleErrorCode,
    readonly meter?: string,
  ) {
    super(code);
  }
}

const DOMAIN = new TextEncoder().encode("convex-crdt/normalized-capsule/v1\0");
const NODE_DOMAIN = new TextEncoder().encode("convex-crdt/node-content/v1\0");
const HEX = /^(?:[0-9a-f]{2})*$/u;

function fail(code: CapsuleErrorCode, meter?: string): never {
  throw new CapsuleError(code, meter);
}

function bytesFromHex(value: string): Uint8Array {
  if (!HEX.test(value)) throw new TypeError("capsule hex must be canonical lowercase byte hex");
  return Uint8Array.from(value.match(/../gu)?.map((byte) => Number.parseInt(byte, 16)) ?? []);
}

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function compare(left: Uint8Array, right: Uint8Array): number {
  const length = Math.min(left.length, right.length);
  for (let index = 0; index < length; index += 1) {
    const difference = left[index]! - right[index]!;
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
}

function nodeRef(bytes: Uint8Array): CapsuleNodeRef {
  const canonicalLength = bytes.length;
  const prefix = new Uint8Array(NODE_DOMAIN.length + 1 + 2 + 4);
  prefix.set(NODE_DOMAIN);
  let cursor = NODE_DOMAIN.length;
  prefix[cursor++] = 5;
  new DataView(prefix.buffer).setUint16(cursor, 1);
  cursor += 2;
  new DataView(prefix.buffer).setUint32(cursor, canonicalLength);
  const rootHashHex = createHash("sha256").update(prefix).update(bytes).digest("hex");
  return { family: "capsule", codec: 1, canonicalLength, rootHashHex };
}

type Ref = { id: string; path: Array<{ key: string } | { index: number }> };

class Reader {
  cursor = 0;
  referencedIds = 0;

  constructor(readonly bytes: Uint8Array) {}

  byte(): number {
    if (this.cursor === this.bytes.length) fail("truncated");
    return this.bytes[this.cursor++]!;
  }

  take(length: number): Uint8Array {
    if (length > this.bytes.length - this.cursor) fail("truncated");
    const result = this.bytes.subarray(this.cursor, this.cursor + length);
    this.cursor += length;
    return result;
  }

  u16(): number {
    const bytes = this.take(2);
    return new DataView(bytes.buffer, bytes.byteOffset, 2).getUint16(0);
  }

  u64(): bigint {
    const bytes = this.take(8);
    return new DataView(bytes.buffer, bytes.byteOffset, 8).getBigUint64(0);
  }

  vu32(): number {
    let value = 0;
    for (let index = 0; index < 5; index += 1) {
      const byte = this.byte();
      if (index === 4 && (byte & 0xf0) !== 0) fail("nonCanonical");
      value += (byte & 0x7f) * 2 ** (7 * index);
      if ((byte & 0x80) === 0) {
        if (index > 0 && (byte & 0x7f) === 0) fail("nonCanonical");
        return value;
      }
    }
    fail("nonCanonical");
  }

  string(maximum?: number): string {
    const length = this.vu32();
    if (maximum !== undefined && length > maximum)
      fail("limitExceeded", "mapAndObjectKeyUtf8Bytes");
    const bytes = this.take(length);
    try {
      return new TextDecoder("utf-8", { fatal: true }).decode(bytes);
    } catch {
      fail("invalidUtf8");
    }
  }

  fixed(width: 24 | 25 | 27): Uint8Array {
    const value = this.take(width);
    if (value.subarray(0, 16).every((byte) => byte === 0)) fail("zeroActor");
    if (
      width === 27 &&
      new DataView(value.buffer, value.byteOffset + 25, 2).getUint16(0) >= 32_768
    ) {
      fail("nonCanonical");
    }
    return value;
  }

  nullable(width: 25 | 27): void {
    const marker = this.byte();
    if (marker === 0) return;
    if (marker !== 1) fail("nonCanonical");
    this.fixed(width);
  }

  address(): void {
    const tag = this.byte();
    if (tag === 0) return;
    if (tag !== 1) fail("unknownTag");
    this.fixed(25);
  }

  bigint(): void {
    const descriptor = this.byte();
    if (descriptor === 0) return;
    if (descriptor === 0x80 || (descriptor > 0x20 && (descriptor < 0x81 || descriptor > 0xa0))) {
      fail("nonCanonical");
    }
    const length = descriptor >= 0x81 ? descriptor - 0x80 : descriptor;
    if (this.take(length)[0] === 0) fail("nonCanonical");
  }

  value(depth = 0, path: Ref["path"] = []): Ref[] {
    const tag = this.byte();
    switch (tag) {
      case 0:
      case 1:
      case 2:
        return [];
      case 3:
        this.string();
        return [];
      case 4:
        this.bigint();
        return [];
      case 5:
        this.take(8);
        return [];
      case 6:
        this.take(this.vu32());
        return [];
      case 7: {
        const id = hex(this.fixed(25));
        return [{ id, path }];
      }
      case 8: {
        if (depth >= NORMALIZED_CAPSULE_LIMITS.valueNesting) fail("limitExceeded", "valueNesting");
        const count = this.vu32();
        if (count > NORMALIZED_CAPSULE_LIMITS.arrayItems) fail("limitExceeded", "arrayItems");
        const refs: Ref[] = [];
        for (let index = 0; index < count; index += 1) {
          refs.push(...this.value(depth + 1, [...path, { index }]));
        }
        return refs;
      }
      case 9: {
        if (depth >= NORMALIZED_CAPSULE_LIMITS.valueNesting) fail("limitExceeded", "valueNesting");
        const count = this.vu32();
        if (count > NORMALIZED_CAPSULE_LIMITS.objectEntries) fail("limitExceeded", "objectEntries");
        const refs: Ref[] = [];
        let prior: Uint8Array | undefined;
        for (let index = 0; index < count; index += 1) {
          const keyStart = this.cursor;
          const key = this.string(NORMALIZED_CAPSULE_LIMITS.mapAndObjectKeyUtf8Bytes);
          const keyBytes = this.bytes.subarray(
            keyStart + (this.cursor - keyStart - new TextEncoder().encode(key).length),
            this.cursor,
          );
          if (prior !== undefined && compare(prior, keyBytes) >= 0) fail("nonCanonical");
          prior = keyBytes;
          refs.push(...this.value(depth + 1, [...path, { key }]));
        }
        return refs;
      }
      default:
        fail("unknownTag");
    }
  }

  idSet(width: 25 | 27): void {
    const count = this.vu32();
    if (count > NORMALIZED_CAPSULE_LIMITS.referencedIdsPerOperation) {
      fail("limitExceeded", "referencedIdsPerOperation");
    }
    this.referencedIds += count;
    if (this.referencedIds > NORMALIZED_CAPSULE_LIMITS.referencedIdsPerGroup) {
      fail("limitExceeded", "referencedIdsPerGroup");
    }
    let prior: Uint8Array | undefined;
    for (let index = 0; index < count; index += 1) {
      const value = this.fixed(width);
      if (prior !== undefined && compare(prior, value) >= 0) fail("nonCanonical");
      prior = value;
    }
  }

  boundary(): void {
    const tag = this.byte();
    if (tag <= 1) return;
    if (tag <= 3) {
      this.fixed(27);
      return;
    }
    fail("unknownTag");
  }
}

type Frame = { tag: number; refs: Ref[]; owner?: { ordinal: number; path: Ref["path"] } };

function readFrame(reader: Reader): Frame {
  const tag = reader.byte();
  if (tag < 0x80 || tag > 0x91) fail("unknownTag");
  const result: Frame = { tag, refs: [] };
  switch (tag) {
    case 0x80:
      break;
    case 0x81: {
      if (reader.byte() > 6) fail("unknownTag");
      const ordinal = reader.byte();
      const pathStart = reader.cursor;
      const count = reader.vu32();
      if (count > NORMALIZED_CAPSULE_LIMITS.valueNesting) fail("limitExceeded", "valueNesting");
      const path: Ref["path"] = [];
      for (let index = 0; index < count; index += 1) {
        const segment = reader.byte();
        if (segment === 0)
          path.push({ key: reader.string(NORMALIZED_CAPSULE_LIMITS.mapAndObjectKeyUtf8Bytes) });
        else if (segment === 1) path.push({ index: reader.vu32() });
        else fail("unknownTag");
      }
      result.owner = { ordinal, path };
      Object.assign(result, { ownerPathBytes: reader.cursor - pathStart });
      break;
    }
    case 0x82:
      reader.address();
      result.refs = reader.value();
      break;
    case 0x83:
      reader.address();
      reader.bigint();
      break;
    case 0x84:
      reader.address();
      result.refs = reader.value();
      break;
    case 0x85:
      reader.address();
      reader.value();
      reader.idSet(25);
      break;
    case 0x86:
      reader.address();
      reader.string(NORMALIZED_CAPSULE_LIMITS.mapAndObjectKeyUtf8Bytes);
      result.refs = reader.value();
      break;
    case 0x87:
      reader.address();
      reader.string(NORMALIZED_CAPSULE_LIMITS.mapAndObjectKeyUtf8Bytes);
      reader.idSet(25);
      break;
    case 0x88:
      reader.address();
      reader.nullable(25);
      result.refs = reader.value();
      break;
    case 0x89:
      reader.address();
      reader.fixed(25);
      reader.nullable(25);
      break;
    case 0x8a:
      reader.address();
      reader.fixed(25);
      break;
    case 0x8b:
      reader.address();
      reader.nullable(27);
      if (reader.string().length === 0) fail("nonCanonical");
      break;
    case 0x8c:
      reader.address();
      reader.idSet(27);
      break;
    case 0x8d:
    case 0x8e: {
      reader.address();
      if (reader.byte() > 3) fail("unknownTag");
      reader.boundary();
      reader.boundary();
      reader.idSet(27);
      reader.string(NORMALIZED_CAPSULE_LIMITS.mapAndObjectKeyUtf8Bytes);
      if (tag === 0x8d) result.refs = reader.value();
      break;
    }
    case 0x8f:
      reader.address();
      reader.nullable(25);
      reader.nullable(25);
      result.refs = reader.value();
      break;
    case 0x90:
      reader.address();
      reader.fixed(25);
      reader.nullable(25);
      reader.nullable(25);
      break;
    case 0x91:
      reader.address();
      reader.fixed(25);
      break;
  }
  if (reader.cursor !== reader.bytes.length) fail("trailingBytes");
  return result;
}

function equalPath(left: Ref["path"], right: Ref["path"]): boolean {
  return JSON.stringify(left) === JSON.stringify(right);
}

function readCapsule(bytes: Uint8Array, expectedRef: CapsuleNodeRef): CapsuleOutcome {
  if (bytes.length > NORMALIZED_CAPSULE_LIMITS.normalizedCapsuleBytes) {
    fail("limitExceeded", "normalizedCapsuleBytes");
  }
  const actualRef = nodeRef(bytes);
  if (expectedRef.family !== "capsule" || expectedRef.codec !== 1) fail("semanticMismatch");
  if (expectedRef.canonicalLength !== bytes.length) fail("lengthMismatch");
  if (expectedRef.rootHashHex !== actualRef.rootHashHex) fail("digestMismatch");
  const reader = new Reader(bytes);
  if (compare(reader.take(DOMAIN.length), DOMAIN) !== 0) fail("invalidDomain");
  const fieldLineageKeyHex = hex(reader.take(32));
  const epoch = reader.u64().toString();
  const groupId = reader.fixed(24);
  const groupIdHex = hex(groupId);
  const deltaTag = reader.byte();
  let delta: "none" | "ordinary" | "visibility";
  const frames: Frame[] = [];
  let ownerPathBytes = 0;
  if (deltaTag === 0) delta = "none";
  else if (deltaTag === 2) {
    delta = "visibility";
    reader.fixed(24);
    if (reader.byte() > 1) fail("nonCanonical");
  } else if (deltaTag === 1) {
    delta = "ordinary";
    const count = reader.vu32();
    if (count === 0) fail("nonCanonical");
    if (count > NORMALIZED_CAPSULE_LIMITS.operationsPerGroup) {
      fail("limitExceeded", "operationsPerGroup");
    }
    for (let index = 0; index < count; index += 1) {
      const length = reader.vu32();
      if (length === 0) fail("nonCanonical");
      const frameReader = new Reader(reader.take(length));
      const frame = readFrame(frameReader);
      ownerPathBytes += Number((frame as Frame & { ownerPathBytes?: number }).ownerPathBytes ?? 0);
      if (ownerPathBytes > NORMALIZED_CAPSULE_LIMITS.ownerPathBytesPerGroup) {
        fail("limitExceeded", "ownerPathBytesPerGroup");
      }
      frames.push(frame);
    }
    for (let ordinal = 0; ordinal < frames.length; ordinal += 1) {
      const owner = frames[ordinal]!.owner;
      if (owner === undefined) continue;
      if (owner.ordinal <= ordinal || owner.ordinal >= frames.length) fail("semanticMismatch");
      const createdId = hex(new Uint8Array([...groupId, ordinal]));
      const publications = frames[owner.ordinal]!.refs.filter(
        (ref) => ref.id === createdId && equalPath(ref.path, owner.path),
      );
      if (publications.length !== 1) fail("semanticMismatch");
    }
  } else fail("unknownTag");
  if (reader.cursor !== bytes.length) fail("trailingBytes");
  return {
    status: "valid",
    fieldLineageKeyHex,
    epoch,
    groupIdHex,
    delta,
    recordTags: frames.map(({ tag }) => `0x${tag.toString(16)}`),
    ownerPathBytes,
    canonicalLength: actualRef.canonicalLength,
    rootHashHex: actualRef.rootHashHex,
  };
}

export function readNormalizedCapsuleFixture(
  inputHex: string,
  expectedRef: CapsuleNodeRef,
): CapsuleOutcome {
  try {
    return readCapsule(bytesFromHex(inputHex), expectedRef);
  } catch (error) {
    if (!(error instanceof CapsuleError)) throw error;
    return { status: "rejected", code: error.code, ...(error.meter ? { meter: error.meter } : {}) };
  }
}

export function normalizedCapsuleNodeRef(inputHex: string): CapsuleNodeRef {
  return nodeRef(bytesFromHex(inputHex));
}
