/**
 * The production operation codec: one authored operation's tag, address, and payload.
 *
 * An operation names where it applies before what it does. The address is either the field's one
 * reserved root or a dynamic container, and a dynamic one carries the 25-byte `ContainerId` derived
 * from its creating operation — never a caller-supplied kind, which `law:crdt-field-scope` reserves
 * for the typed ref the engine derives itself.
 */

import {
  ByteReader,
  readBigint,
  readValue,
  Refusal,
  refuse,
  type ValueMeter,
  type ValueRejection,
} from "./value.js";

const OPERATION_ID_BYTES = 25;
const GROUP_ID_BYTES = 24;
const ACTOR_BYTES = 16;
/** A `ScalarId` is an `OperationId` plus its `u16` offset; v1 caps the offset at 32,767. */
const SCALAR_ID_BYTES = OPERATION_ID_BYTES + 2;
const MAX_SCALAR_OFFSET = 32_767;
/** Seven container kinds, in the order `law:noun-crdt` registers them. */
const CONTAINER_KINDS = [
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
] as const;

export type ContainerKind = (typeof CONTAINER_KINDS)[number];

export type OperationType =
  | "containerCreate"
  | "registerAssign"
  | "countAdd"
  | "setAdd"
  | "setRetract"
  | "mapAssign"
  | "mapRetract"
  | "sequenceInsert"
  | "sequenceMove"
  | "sequenceRetract"
  | "textInsert"
  | "textRetract"
  | "textMarkAssign"
  | "textMarkRetract"
  | "treeInsert"
  | "treeMove"
  | "treeRetract"
  | "groupVisibilityAssign";

const OPERATION_TYPES: readonly OperationType[] = [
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
];

export type OperationRejection = ValueRejection | "scalarOffsetOverflow" | "trailingBytes";

export type OperationResult =
  | { readonly status: "valid"; readonly type: OperationType }
  | {
      readonly status: "rejected";
      readonly code: OperationRejection;
      readonly meter?: ValueMeter;
    };

/**
 * Root or one dynamic container; a dynamic address carries the container's own identity.
 *
 * An unrecognised marker is `unknownTag`, matching the container kind and the mark affinity. The
 * corpus is not uniform about this — a nullable presence marker with the same two legal values
 * refuses as `nonCanonical` — but both reference subjects already answer `unknownTag` here, and a
 * third implementation is no place to redefine a code.
 */
const readAddress = (reader: ByteReader): void => {
  const marker = reader.byte();
  if (marker === 0x00) return;
  if (marker !== 0x01) refuse("unknownTag");
  const containerId = reader.take(OPERATION_ID_BYTES);
  if (containerId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
};

/** An absent-or-present marker: anything but the two spellings is not a third meaning. */
const readOptional = (reader: ByteReader, read: () => void): void => {
  const marker = reader.byte();
  if (marker === 0x00) return;
  if (marker !== 0x01) refuse("nonCanonical");
  read();
};

const readString = (reader: ByteReader): Uint8Array => reader.take(reader.vu32());

/**
 * A nonempty, strictly ascending run of scalar identities.
 *
 * Ascending by raw bytes rather than by any decimal reading of the counter, so one set of scalars
 * has exactly one encoding; the corpus carries a decimal-lexical ordering to refuse. Strictness is
 * what rejects a duplicate.
 */
const readScalarIds = (reader: ByteReader): void => {
  const count = reader.vu32();
  if (count === 0) refuse("nonCanonical");
  let previous: Uint8Array | undefined;
  for (let index = 0; index < count; index += 1) {
    const scalar = reader.take(SCALAR_ID_BYTES);
    if (scalar.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
    const offset = (scalar[OPERATION_ID_BYTES]! << 8) + scalar[OPERATION_ID_BYTES + 1]!;
    if (offset > MAX_SCALAR_OFFSET) refuse("scalarOffsetOverflow");
    if (previous !== undefined) {
      let order = 0;
      for (let at = 0; at < SCALAR_ID_BYTES && order === 0; at += 1) {
        order = previous[at]! - scalar[at]!;
      }
      if (order >= 0) refuse("nonCanonical");
    }
    previous = scalar;
  }
};

/** Two bits: bit one expands the start, bit zero expands the end. No third spelling. */
const readAffinity = (reader: ByteReader): void => {
  const affinity = reader.byte();
  if (affinity > 0b11) refuse("unknownTag");
};

const readPayload = (reader: ByteReader, type: OperationType): void => {
  switch (type) {
    case "containerCreate": {
      const kind = reader.byte();
      if (kind >= CONTAINER_KINDS.length) refuse("unknownTag");
      return;
    }
    case "groupVisibilityAssign": {
      const groupId = reader.take(GROUP_ID_BYTES);
      if (groupId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
      const visible = reader.byte();
      if (visible > 0x01) refuse("nonCanonical");
      return;
    }
    default:
      break;
  }

  readAddress(reader);
  switch (type) {
    case "registerAssign":
    case "setAdd":
    case "setRetract":
      readValue(reader);
      return;
    case "countAdd":
      // A bare signed magnitude, not a tagged value: the container already says the delta is an
      // integer, so a value tag would be a second statement of the same thing.
      readBigint(reader);
      return;
    case "mapAssign":
      readString(reader);
      readValue(reader);
      return;
    case "mapRetract":
      readString(reader);
      return;
    case "sequenceInsert":
      readOptional(reader, () => void reader.take(OPERATION_ID_BYTES));
      readValue(reader);
      return;
    case "sequenceMove":
      reader.take(OPERATION_ID_BYTES);
      readOptional(reader, () => void reader.take(OPERATION_ID_BYTES));
      return;
    case "sequenceRetract":
      reader.take(OPERATION_ID_BYTES);
      return;
    case "textInsert": {
      readOptional(reader, () => void reader.take(SCALAR_ID_BYTES));
      const text = readString(reader);
      if (text.length === 0) refuse("nonCanonical");
      return;
    }
    case "textRetract":
      readScalarIds(reader);
      return;
    case "textMarkAssign":
      readScalarIds(reader);
      readString(reader);
      readValue(reader);
      readAffinity(reader);
      return;
    case "textMarkRetract":
      readScalarIds(reader);
      readString(reader);
      readAffinity(reader);
      return;
    case "treeInsert":
      readOptional(reader, () => void reader.take(OPERATION_ID_BYTES));
      readOptional(reader, () => void reader.take(OPERATION_ID_BYTES));
      readValue(reader);
      return;
    case "treeMove":
      reader.take(OPERATION_ID_BYTES);
      readOptional(reader, () => void reader.take(OPERATION_ID_BYTES));
      readOptional(reader, () => void reader.take(OPERATION_ID_BYTES));
      return;
    case "treeRetract":
      reader.take(OPERATION_ID_BYTES);
      return;
    default:
      refuse("unknownTag");
  }
};

/**
 * Reads one operation from a shared reader, leaving it positioned after that operation.
 *
 * Operations inside a group are concatenated rather than length-prefixed, so their widths are
 * known only by decoding them: a group body is read by calling this once per declared operation.
 */
export function readOperation(reader: ByteReader): OperationType {
  const tag = reader.byte();
  const type = OPERATION_TYPES[tag];
  if (type === undefined) refuse("unknownTag");
  readPayload(reader, type);
  return type;
}

/** Decodes one operation alone. A suffix is never ignored: it owns its whole frame. */
export function decodeOperation(bytes: Uint8Array): OperationResult {
  try {
    const reader = new ByteReader(bytes);
    const type = readOperation(reader);
    if (!reader.exhausted) refuse("trailingBytes");
    return { status: "valid", type };
  } catch (error) {
    if (error instanceof Refusal) {
      const code = error.code as OperationRejection;
      return error.meter === undefined
        ? { status: "rejected", code }
        : { status: "rejected", code, meter: error.meter };
    }
    throw error;
  }
}
