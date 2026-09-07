/**
 * Authoring: turning an application's edits into the canonical bytes of one atomic group.
 *
 * A group is the authoring boundary, and it is the only one. Every verb here appends an operation
 * to the group being built and nothing is observable until that group closes, so a caller cannot
 * publish half an edit — there is no `commit`, no `abort`, and no way to hold a group open across
 * an await that might not return (`law:domain-verbs`).
 *
 * The encoder is a transcription of the decoder's own grammar rather than a second reading of the
 * specification. Anything the two could disagree about would be a place where a group this kernel
 * authored decoded as something else, on the very peer it was written for.
 */

import { GROUP_PRELUDE_BYTES } from "./codec.js";
import { concat } from "./identity.js";
import {
  CONTAINER_KINDS,
  readAuthored,
  type AuthoredOperation,
  type ContainerKind,
} from "./operation.js";
import { ByteReader, refuse, type CrdtValue } from "./value.js";

const encoder = new TextEncoder();

const OPERATION_TYPES = [
  "containerCreate",
  "registerAssign",
  "countAdd",
  "setAdd",
  "setRetract",
  "mapAssign",
  "mapRetract",
  "sequenceInsert",
  "sequenceMove",
  "sequenceRetract",
  "textInsert",
  "textRetract",
  "textMarkAssign",
  "textMarkRetract",
  "treeInsert",
  "treeMove",
  "treeRetract",
  "groupVisibilityAssign",
] as const;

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

export type GroupHeader = {
  readonly groupId: Uint8Array;
  readonly epoch: bigint;
  readonly authorContextRoot: Uint8Array;
};

/**
 * The whole group: prelude and concatenated operations, with the declared length written last.
 *
 * The length is derived from the finished bytes rather than predicted, because it is the one field
 * a decoder checks against the frame it actually received. A predicted length that drifted from the
 * body would make every group this kernel wrote unreadable.
 */
export const encodeGroup = (
  header: GroupHeader,
  operations: readonly AuthoredOperation[],
): Uint8Array => {
  if (operations.length === 0 || operations.length > 256) refuse("limitExceeded");
  const body = concat(...operations.map(encodeOperation));
  const declared = GROUP_PRELUDE_BYTES + body.length;
  return concat(
    encoder.encode("CGRP"),
    u8(1),
    u32be(declared),
    header.groupId,
    u64be(header.epoch),
    header.authorContextRoot,
    u16be(operations.length),
    body,
  );
};

export const decodeGroupOperations = (bytes: Uint8Array, count: number): AuthoredOperation[] => {
  const reader = new ByteReader(bytes.subarray(GROUP_PRELUDE_BYTES));
  const operations: AuthoredOperation[] = [];
  for (let ordinal = 0; ordinal < count; ordinal += 1) operations.push(readAuthored(reader));
  if (!reader.exhausted) refuse("trailingBytes");
  return operations;
};

/**
 * The authoring capability handed to one `group.create` callback.
 *
 * It is a capability rather than a handle: it works only while the callback is running, so a caller
 * that stashes it and writes later finds it inert. Authoring after the group closed would be
 * authoring into a group whose identity has already been spent.
 */
export class GroupAuthor {
  private readonly operations: AuthoredOperation[] = [];
  private closed = false;

  private add(operation: AuthoredOperation): number {
    if (this.closed) refuse("nonCanonical");
    // The ordinal is the operation's own identity within the group, and it is assigned here rather
    // than chosen: a caller-chosen ordinal could collide with one already spent.
    this.operations.push(operation);
    return this.operations.length - 1;
  }

  /** `container.create` — a new dynamic container of one kind, owned by a later publication. */
  createContainer(kind: ContainerKind): number {
    return this.add({ type: "containerCreate", kind: CONTAINER_KINDS.indexOf(kind) });
  }

  assignRegister(container: Uint8Array | null, value: CrdtValue): number {
    return this.add({ type: "registerAssign", address: container, value });
  }

  /** `count.add` — an exact signed contribution, never a replacement of the total. */
  addCount(container: Uint8Array | null, delta: bigint): number {
    return this.add({ type: "countAdd", address: container, delta });
  }

  addToSet(container: Uint8Array | null, value: CrdtValue): number {
    return this.add({ type: "setAdd", address: container, value });
  }

  retractFromSet(container: Uint8Array | null, value: CrdtValue): number {
    return this.add({ type: "setRetract", address: container, value });
  }

  assignMap(container: Uint8Array | null, key: string, value: CrdtValue): number {
    return this.add({ type: "mapAssign", address: container, key: encoder.encode(key), value });
  }

  retractMap(container: Uint8Array | null, key: string): number {
    return this.add({ type: "mapRetract", address: container, key: encoder.encode(key) });
  }

  insertSequence(container: Uint8Array | null, after: Uint8Array | null, value: CrdtValue): number {
    return this.add({ type: "sequenceInsert", address: container, after, value });
  }

  moveSequence(
    container: Uint8Array | null,
    elementId: Uint8Array,
    after: Uint8Array | null,
  ): number {
    return this.add({ type: "sequenceMove", address: container, elementId, after });
  }

  retractSequence(container: Uint8Array | null, elementId: Uint8Array): number {
    return this.add({ type: "sequenceRetract", address: container, elementId });
  }

  insertText(container: Uint8Array | null, after: Uint8Array | null, text: string): number {
    const encoded = encoder.encode(text);
    // An empty insert has no scalars to place and no identity to name; it is not a smaller edit.
    if (encoded.length === 0) refuse("nonCanonical");
    return this.add({ type: "textInsert", address: container, after, text: encoded });
  }

  retractText(container: Uint8Array | null, ids: readonly Uint8Array[]): number {
    return this.add({ type: "textRetract", address: container, scalarIds: [...ids] });
  }

  assignMark(
    container: Uint8Array | null,
    ids: readonly Uint8Array[],
    key: string,
    value: CrdtValue,
    affinity: number,
  ): number {
    return this.add({
      type: "textMarkAssign",
      address: container,
      scalarIds: [...ids],
      key: encoder.encode(key),
      value,
      affinity,
    });
  }

  retractMark(
    container: Uint8Array | null,
    ids: readonly Uint8Array[],
    key: string,
    affinity: number,
  ): number {
    return this.add({
      type: "textMarkRetract",
      address: container,
      scalarIds: [...ids],
      key: encoder.encode(key),
      affinity,
    });
  }

  insertTree(
    container: Uint8Array | null,
    parent: Uint8Array | null,
    after: Uint8Array | null,
    value: CrdtValue,
  ): number {
    return this.add({ type: "treeInsert", address: container, parent, after, value });
  }

  moveTree(
    container: Uint8Array | null,
    nodeId: Uint8Array,
    parent: Uint8Array | null,
    after: Uint8Array | null,
  ): number {
    return this.add({ type: "treeMove", address: container, nodeId, parent, after });
  }

  retractTree(container: Uint8Array | null, nodeId: Uint8Array): number {
    return this.add({ type: "treeRetract", address: container, nodeId });
  }

  /**
   * Close the group and produce its bytes.
   *
   * Closing is what makes the work observable, and it happens once. The author is inert afterwards
   * rather than reusable, so a caller cannot append to a group whose identity has been spent.
   */
  finish(header: GroupHeader): Uint8Array {
    if (this.closed) refuse("nonCanonical");
    this.closed = true;
    return encodeGroup(header, this.operations);
  }

  get length(): number {
    return this.operations.length;
  }
}

/**
 * `group.visibility.assign` — the sole-operation control group.
 *
 * It is its own group and never mixed with ordinary operations, so hiding a group can never be an
 * incidental side effect of an edit that was about something else.
 */
export const encodeVisibilityGroup = (
  header: GroupHeader,
  targetGroupId: Uint8Array,
  visible: boolean,
): Uint8Array =>
  encodeGroup(header, [{ type: "groupVisibilityAssign", groupId: targetGroupId, visible }]);

export { OPERATION_TYPES };
