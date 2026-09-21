/**
 * The production operation codec: one authored operation's tag, address, and payload.
 *
 * An operation names where it applies before what it does. The address is either the field's one
 * reserved root or a dynamic container, and a dynamic one carries the 25-byte `ContainerId` derived
 * from its creating operation — never a caller-supplied kind, which the rule reserves
 * for the typed ref the engine derives itself.
 */

import { framed, optional, u8, vu32 } from "./bytes.js";
import { compareBytes, concat } from "./identity.js";
import type { ByteReader } from "./reader.js";
import { refuse } from "./refusal.js";
import { Magnitude, Value, type MergeValue } from "./value.js";

const OPERATION_ID_BYTES = 25;
const GROUP_ID_BYTES = 24;
const ACTOR_BYTES = 16;
/** A `ScalarId` is an `OperationId` plus its `u16` offset; protocol caps the offset at 32,767. */
const SCALAR_ID_BYTES = OPERATION_ID_BYTES + 2;
const MAX_SCALAR_OFFSET = 32_767;
/** Seven container kinds, in the order the rule registers them. */
export const CONTAINER_KINDS = [
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
] as const;

export type ContainerKind = (typeof CONTAINER_KINDS)[number];

export const ContainerKind = {
  /** The container kind a value names, or `undefined`. */
  decode(value: unknown): ContainerKind | undefined {
    return CONTAINER_KINDS.find((kind) => kind === value);
  },
};

export type OperationType = (typeof OPERATION_TYPES)[number];

export const OPERATION_TYPES = [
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

export type AuthoredOperation =
  | { readonly type: "containerCreate"; readonly kind: number }
  | {
      readonly type: "groupVisibilityAssign";
      readonly groupId: Uint8Array;
      readonly visible: boolean;
    }
  | ({ readonly address: Uint8Array | null } & (
      | { readonly type: "registerAssign" | "setAdd" | "setRetract"; readonly value: MergeValue }
      | { readonly type: "countAdd"; readonly delta: bigint }
      | { readonly type: "mapAssign"; readonly key: Uint8Array; readonly value: MergeValue }
      | { readonly type: "mapRetract"; readonly key: Uint8Array }
      | {
          readonly type: "sequenceInsert";
          readonly after: Uint8Array | null;
          readonly value: MergeValue;
        }
      | {
          readonly type: "sequenceMove";
          readonly elementId: Uint8Array;
          readonly after: Uint8Array | null;
        }
      | { readonly type: "sequenceRetract"; readonly elementId: Uint8Array }
      | {
          readonly type: "textInsert";
          readonly after: Uint8Array | null;
          readonly text: Uint8Array;
        }
      | { readonly type: "textRetract"; readonly scalarIds: readonly Uint8Array[] }
      | {
          readonly type: "textMarkAssign";
          readonly scalarIds: readonly Uint8Array[];
          readonly key: Uint8Array;
          readonly value: MergeValue;
          readonly affinity: number;
        }
      | {
          readonly type: "textMarkRetract";
          readonly scalarIds: readonly Uint8Array[];
          readonly key: Uint8Array;
          readonly affinity: number;
        }
      | {
          readonly type: "treeInsert";
          readonly parent: Uint8Array | null;
          readonly after: Uint8Array | null;
          readonly value: MergeValue;
        }
      | {
          readonly type: "treeMove";
          readonly nodeId: Uint8Array;
          readonly parent: Uint8Array | null;
          readonly after: Uint8Array | null;
        }
      | { readonly type: "treeRetract"; readonly nodeId: Uint8Array }
    ));

/** the rule bounds one operation's referenced identities before any are read. */
const MAX_REFERENCED_IDS_PER_OPERATION = 4_096;

/**
 * Root or one dynamic container; a dynamic address carries the container's own identity.
 *
 * An unrecognised marker is `unknownTag`, matching the container kind and the mark affinity. The
 * corpus is not uniform about this — a nullable presence marker with the same two legal values
 * refuses as `nonCanonical` — but both reference subjects already answer `unknownTag` here, and a
 * third implementation is no place to redefine a code.
 */
const readAddress = (reader: ByteReader): Uint8Array | null => {
  const marker = reader.byte();
  if (marker === 0x00) {
    return null;
  }
  if (marker !== 0x01) refuse("unknownTag");
  const containerId = reader.take(OPERATION_ID_BYTES);
  if (containerId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
  return containerId;
};

/** An absent-or-present marker: anything but the two spellings is not a third meaning. */
const readOptional = <T>(reader: ByteReader, read: () => T): T | null => {
  const marker = reader.byte();
  if (marker === 0x00) return null;
  if (marker !== 0x01) refuse("nonCanonical");
  return read();
};

const readString = (reader: ByteReader): Uint8Array => reader.take(reader.vu32());

/**
 * A nonempty, strictly ascending run of scalar identities.
 *
 * Ascending by raw bytes rather than by any decimal reading of the counter, so one set of scalars
 * has exactly one encoding; the corpus carries a decimal-lexical ordering to refuse. Strictness is
 * what rejects a duplicate.
 */
const readScalarIds = (reader: ByteReader): Uint8Array[] => {
  const count = reader.vu32();
  // Checked on the declared count, before a single identity is read: a push must not be able to
  // make a decoder allocate for items it never carried.
  if (count > MAX_REFERENCED_IDS_PER_OPERATION) {
    refuse("limitExceeded", "referencedIdsPerOperation");
  }
  if (count === 0) refuse("nonCanonical");
  const scalars: Uint8Array[] = [];
  let previous: Uint8Array | undefined;
  for (let index = 0; index < count; index += 1) {
    const scalar = reader.take(SCALAR_ID_BYTES);
    scalars.push(scalar);
    if (scalar.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
    const offset = new DataView(scalar.buffer, scalar.byteOffset).getUint16(OPERATION_ID_BYTES);
    if (offset > MAX_SCALAR_OFFSET) refuse("scalarOffsetOverflow");
    if (previous !== undefined && compareBytes(previous, scalar) >= 0) refuse("nonCanonical");
    previous = scalar;
  }
  return scalars;
};

/** Two bits: bit one expands the start, bit zero expands the end. No third spelling. */
const readAffinity = (reader: ByteReader): number => {
  const affinity = reader.byte();
  if (affinity > 0b11) refuse("unknownTag");
  return affinity;
};

const readPayload = (reader: ByteReader, type: OperationType): AuthoredOperation => {
  switch (type) {
    case "containerCreate": {
      const kind = reader.byte();
      if (kind >= CONTAINER_KINDS.length) refuse("unknownTag");
      return { type, kind };
    }
    case "groupVisibilityAssign": {
      const groupId = reader.take(GROUP_ID_BYTES);
      if (groupId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
      const visible = reader.byte();
      if (visible > 0x01) refuse("nonCanonical");
      return { type, groupId, visible: visible === 0x01 };
    }
    default:
      break;
  }

  const address = readAddress(reader);
  const operationId = (): Uint8Array => reader.take(OPERATION_ID_BYTES);

  switch (type) {
    case "registerAssign":
    case "setAdd":
    case "setRetract":
      return { type, address, value: Value.decode(reader) };
    case "countAdd":
      return { type, address, delta: Magnitude.decode(reader) };
    case "mapAssign": {
      const key = readString(reader);
      return { type, address, key, value: Value.decode(reader) };
    }
    case "mapRetract":
      return { type, address, key: readString(reader) };
    case "sequenceInsert": {
      const after = readOptional(reader, operationId);
      return { type, address, after, value: Value.decode(reader) };
    }
    case "sequenceMove": {
      const elementId = operationId();
      return { type, address, elementId, after: readOptional(reader, operationId) };
    }
    case "sequenceRetract":
      return { type, address, elementId: operationId() };
    case "textInsert": {
      const after = readOptional(reader, () => reader.take(SCALAR_ID_BYTES));
      const text = readString(reader);
      if (text.length === 0) refuse("nonCanonical");
      return { type, address, after, text };
    }
    case "textRetract":
      return { type, address, scalarIds: readScalarIds(reader) };
    case "textMarkAssign": {
      const scalarIds = readScalarIds(reader);
      const key = readString(reader);
      const value = Value.decode(reader);
      return { type, address, scalarIds, key, value, affinity: readAffinity(reader) };
    }
    case "textMarkRetract": {
      const scalarIds = readScalarIds(reader);
      const key = readString(reader);
      return { type, address, scalarIds, key, affinity: readAffinity(reader) };
    }
    case "treeInsert": {
      const parent = readOptional(reader, operationId);
      const after = readOptional(reader, operationId);
      return { type, address, parent, after, value: Value.decode(reader) };
    }
    case "treeMove": {
      const nodeId = operationId();
      return {
        type,
        address,
        nodeId,
        parent: readOptional(reader, operationId),
        after: readOptional(reader, operationId),
      };
    }
    case "treeRetract":
      return { type, address, nodeId: operationId() };
    default:
      refuse("unknownTag");
  }
};

const scalarIds = (ids: readonly Uint8Array[]): Uint8Array => concat(vu32(ids.length), ...ids);

export const Authored = {
  decode(reader: ByteReader): AuthoredOperation {
    const tag = reader.byte();
    const type = OPERATION_TYPES[tag];
    if (type === undefined) refuse("unknownTag");
    return readPayload(reader, type);
  },

  encode(operation: AuthoredOperation): Uint8Array {
    const tag = u8(OPERATION_TYPES.indexOf(operation.type));
    switch (operation.type) {
      case "containerCreate":
        return concat(tag, u8(operation.kind));
      case "groupVisibilityAssign":
        return concat(tag, operation.groupId, u8(operation.visible ? 0x01 : 0x00));
      case "registerAssign":
      case "setAdd":
      case "setRetract":
        return concat(tag, optional(operation.address), Value.encode(operation.value));
      case "countAdd":
        return concat(tag, optional(operation.address), Magnitude.encode(operation.delta));
      case "mapAssign":
        return concat(
          tag,
          optional(operation.address),
          framed(operation.key),
          Value.encode(operation.value),
        );
      case "mapRetract":
        return concat(tag, optional(operation.address), framed(operation.key));
      case "sequenceInsert":
        return concat(
          tag,
          optional(operation.address),
          optional(operation.after),
          Value.encode(operation.value),
        );
      case "sequenceMove":
        return concat(
          tag,
          optional(operation.address),
          operation.elementId,
          optional(operation.after),
        );
      case "sequenceRetract":
        return concat(tag, optional(operation.address), operation.elementId);
      case "textInsert":
        return concat(
          tag,
          optional(operation.address),
          optional(operation.after),
          framed(operation.text),
        );
      case "textRetract":
        return concat(tag, optional(operation.address), scalarIds(operation.scalarIds));
      case "textMarkAssign":
        return concat(
          tag,
          optional(operation.address),
          scalarIds(operation.scalarIds),
          framed(operation.key),
          Value.encode(operation.value),
          u8(operation.affinity),
        );
      case "textMarkRetract":
        return concat(
          tag,
          optional(operation.address),
          scalarIds(operation.scalarIds),
          framed(operation.key),
          u8(operation.affinity),
        );
      case "treeInsert":
        return concat(
          tag,
          optional(operation.address),
          optional(operation.parent),
          optional(operation.after),
          Value.encode(operation.value),
        );
      case "treeMove":
        return concat(
          tag,
          optional(operation.address),
          operation.nodeId,
          optional(operation.parent),
          optional(operation.after),
        );
      case "treeRetract":
        return concat(tag, optional(operation.address), operation.nodeId);
    }
  },

  /** The container kind an operation contributes to; a control operation contributes to none. */
  kind(operation: AuthoredOperation): ContainerKind | null {
    switch (operation.type) {
      case "registerAssign":
        return "register";
      case "countAdd":
        return "count";
      case "setAdd":
      case "setRetract":
        return "set";
      case "mapAssign":
      case "mapRetract":
        return "map";
      case "sequenceInsert":
      case "sequenceMove":
      case "sequenceRetract":
        return "sequence";
      case "textInsert":
      case "textRetract":
      case "textMarkAssign":
      case "textMarkRetract":
        return "text";
      case "treeInsert":
      case "treeMove":
      case "treeRetract":
        return "tree";
      case "containerCreate":
      case "groupVisibilityAssign":
        return null;
    }
  },
};
