import { GROUP_PRELUDE_BYTES } from "./codec.js";
import { compareBytes, concat } from "./identity.js";
import { OPERATION_TYPES, readAuthored, type AuthoredOperation } from "./operation.js";
import { ByteReader, refuse, type CrdtValue } from "./value.js";

const encoder = new TextEncoder();

const u8 = (value: number): Uint8Array => Uint8Array.of(value);

const u64be = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value, false);
  return bytes;
};

const u32be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value, false);
  return bytes;
};

const u16be = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value, false);
  return bytes;
};

/** Minimal LEB128 — the same spelling the decoder accepts and no other. */
const vu32 = (value: number): Uint8Array => {
  const bytes: number[] = [];
  let rest = value;
  do {
    const byte = rest & 0x7f;
    rest >>>= 7;
    bytes.push(rest === 0 ? byte : byte | 0x80);
  } while (rest !== 0);
  return Uint8Array.from(bytes);
};

const framed = (bytes: Uint8Array): Uint8Array => concat(vu32(bytes.length), bytes);

/** Absent is one byte; present is its marker and the value. No third spelling. */
const optional = (value: Uint8Array | null): Uint8Array =>
  value === null ? u8(0x00) : concat(u8(0x01), value);

const address = (container: Uint8Array | null): Uint8Array => optional(container);

/**
 * A bare signed magnitude: a descriptor byte carrying the sign and the length, then minimal
 * big-endian bytes. Zero has one spelling — no sign, no magnitude — so a signed zero cannot exist.
 */
const bigintBody = (value: bigint): Uint8Array => {
  if (value === 0n) return u8(0x00);
  const negative = value < 0n;
  let magnitude = negative ? -value : value;
  const bytes: number[] = [];
  while (magnitude > 0n) {
    bytes.unshift(Number(magnitude & 0xffn));
    magnitude >>= 8n;
  }
  return concat(u8((negative ? 0x80 : 0x00) | bytes.length), Uint8Array.from(bytes));
};

/** The production value codec, written in the tag order the decoder reads. */
export const encodeValue = (value: CrdtValue): Uint8Array => {
  switch (value.kind) {
    case "null":
      return u8(0x00);
    case "boolean":
      return u8(value.value ? 0x02 : 0x01);
    case "string":
      return concat(u8(0x03), framed(encoder.encode(value.value)));
    case "bigint":
      return concat(u8(0x04), bigintBody(value.value));
    case "number":
      return concat(u8(0x05), u64be(value.bits));
    case "bytes":
      return concat(u8(0x06), framed(value.value));
    case "container":
      return concat(u8(0x07), value.operationId);
    case "array":
      return concat(u8(0x08), vu32(value.items.length), ...value.items.map(encodeValue));
    case "object":
      return concat(
        u8(0x09),
        vu32(value.entries.length),
        ...value.entries.flatMap((entry) => [
          framed(encoder.encode(entry.key)),
          encodeValue(entry.value),
        ]),
      );
  }
};

const scalarIds = (ids: readonly Uint8Array[]): Uint8Array => concat(vu32(ids.length), ...ids);

export const encodeOperation = (operation: AuthoredOperation): Uint8Array => {
  const tag = u8(OPERATION_TYPES.indexOf(operation.type));
  switch (operation.type) {
    case "containerCreate":
      return concat(tag, u8(operation.kind));
    case "groupVisibilityAssign":
      return concat(tag, operation.groupId, u8(operation.visible ? 0x01 : 0x00));
    case "registerAssign":
    case "setAdd":
    case "setRetract":
      return concat(tag, address(operation.address), encodeValue(operation.value));
    case "countAdd":
      return concat(tag, address(operation.address), bigintBody(operation.delta));
    case "mapAssign":
      return concat(
        tag,
        address(operation.address),
        framed(operation.key),
        encodeValue(operation.value),
      );
    case "mapRetract":
      return concat(tag, address(operation.address), framed(operation.key));
    case "sequenceInsert":
      return concat(
        tag,
        address(operation.address),
        optional(operation.after),
        encodeValue(operation.value),
      );
    case "sequenceMove":
      return concat(
        tag,
        address(operation.address),
        operation.elementId,
        optional(operation.after),
      );
    case "sequenceRetract":
      return concat(tag, address(operation.address), operation.elementId);
    case "textInsert":
      return concat(
        tag,
        address(operation.address),
        optional(operation.after),
        framed(operation.text),
      );
    case "textRetract":
      return concat(tag, address(operation.address), scalarIds(operation.scalarIds));
    case "textMarkAssign":
      return concat(
        tag,
        address(operation.address),
        scalarIds(operation.scalarIds),
        framed(operation.key),
        encodeValue(operation.value),
        u8(operation.affinity),
      );
    case "textMarkRetract":
      return concat(
        tag,
        address(operation.address),
        scalarIds(operation.scalarIds),
        framed(operation.key),
        u8(operation.affinity),
      );
    case "treeInsert":
      return concat(
        tag,
        address(operation.address),
        optional(operation.parent),
        optional(operation.after),
        encodeValue(operation.value),
      );
    case "treeMove":
      return concat(
        tag,
        address(operation.address),
        operation.nodeId,
        optional(operation.parent),
        optional(operation.after),
      );
    case "treeRetract":
      return concat(tag, address(operation.address), operation.nodeId);
  }
};

/** One actor's leaf of the clock a group was authored against. */
export type ContextLeaf = {
  readonly actor: Uint8Array;
  readonly counter: bigint;
  readonly height: bigint;
};

export type GroupHeader = {
  readonly groupId: Uint8Array;
  readonly epoch: bigint;
  readonly authorContextRoot: Uint8Array;
  /**
   * The leaves the root digests, sorted by actor; empty exactly when the root is all zero. They
   * follow the operations on the wire so the 70-byte prelude and every zero-leaf frame keep their
   * spelling.
   */
  readonly authorContext?: readonly ContextLeaf[];
};

/** `actor 16 || throughCounter 8 || terminalHeight 8`. */
export const CONTEXT_LEAF_BYTES = 32;
/** One leaf per actor the author had applied, bounded as the checkpoint clock is. */
export const MAX_CONTEXT_LEAVES = 4096;

/** Derive the declared length from finished bytes; the decoder checks it against the received frame. */
export const encodeGroup = (
  header: GroupHeader,
  operations: readonly AuthoredOperation[],
): Uint8Array => {
  if (operations.length === 0 || operations.length > 256) refuse("limitExceeded");
  const context = header.authorContext ?? [];
  if (context.length > MAX_CONTEXT_LEAVES) refuse("limitExceeded");
  const body = concat(...operations.map(encodeOperation));
  const leaves = concat(
    ...context.map((leaf) => concat(leaf.actor, u64be(leaf.counter), u64be(leaf.height))),
  );
  const declared = GROUP_PRELUDE_BYTES + body.length + leaves.length;
  return concat(
    u32be(declared),
    header.groupId,
    u64be(header.epoch),
    header.authorContextRoot,
    u16be(operations.length),
    body,
    leaves,
  );
};

export const decodeGroupOperations = (bytes: Uint8Array, count: number): AuthoredOperation[] =>
  decodeGroupBody(bytes, count, false).operations;

/** The operations and, after them, the context leaves; a frame committing to no root carries none. */
export const decodeGroupBody = (
  bytes: Uint8Array,
  count: number,
  rooted: boolean,
): { operations: AuthoredOperation[]; context: ContextLeaf[] } => {
  const body = bytes.subarray(GROUP_PRELUDE_BYTES);
  if (count > body.length) refuse("truncated");
  const reader = new ByteReader(body);
  const operations: AuthoredOperation[] = [];
  for (let ordinal = 0; ordinal < count; ordinal += 1) operations.push(readAuthored(reader));
  const rest = reader.rest;
  if (rest.length % CONTEXT_LEAF_BYTES !== 0) refuse("trailingBytes");
  const leafCount = rest.length / CONTEXT_LEAF_BYTES;
  if (leafCount > MAX_CONTEXT_LEAVES || (!rooted && leafCount !== 0)) refuse("nonCanonical");
  const context: ContextLeaf[] = [];
  for (let index = 0; index < leafCount; index += 1) {
    const at = index * CONTEXT_LEAF_BYTES;
    const actor = rest.slice(at, at + 16);
    const previous = context.at(-1);
    if (previous !== undefined && compareBytes(previous.actor, actor) >= 0) refuse("nonCanonical");
    const view = new DataView(rest.buffer, rest.byteOffset + at, CONTEXT_LEAF_BYTES);
    context.push({
      actor,
      counter: view.getBigUint64(16, false),
      height: view.getBigUint64(24, false),
    });
  }
  return { operations, context };
};
