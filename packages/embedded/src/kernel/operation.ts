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
  type CrdtValue,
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

/**
 * One decoded operation, in the shape the authoring surface builds and the encoder writes back.
 *
 * Kept structurally identical to the wire order so that encoding is a transcription rather than a
 * second design. Anything the two could disagree about would be a place where a group this kernel
 * authored decoded as something else.
 */
export type AuthoredOperation =
  | { readonly type: "containerCreate"; readonly kind: number }
  | {
      readonly type: "groupVisibilityAssign";
      readonly groupId: Uint8Array;
      readonly visible: boolean;
    }
  | ({ readonly address: Uint8Array | null } & (
      | { readonly type: "registerAssign" | "setAdd" | "setRetract"; readonly value: CrdtValue }
      | { readonly type: "countAdd"; readonly delta: bigint }
      | { readonly type: "mapAssign"; readonly key: Uint8Array; readonly value: CrdtValue }
      | { readonly type: "mapRetract"; readonly key: Uint8Array }
      | {
          readonly type: "sequenceInsert";
          readonly after: Uint8Array | null;
          readonly value: CrdtValue;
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
          readonly value: CrdtValue;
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
          readonly value: CrdtValue;
        }
      | {
          readonly type: "treeMove";
          readonly nodeId: Uint8Array;
          readonly parent: Uint8Array | null;
          readonly after: Uint8Array | null;
        }
      | { readonly type: "treeRetract"; readonly nodeId: Uint8Array }
    ));

export type OperationRejection = ValueRejection | "scalarOffsetOverflow" | "trailingBytes";

/** `law:crdt-identity-v1` bounds one operation's referenced identities before any are read. */
const MAX_REFERENCED_IDS_PER_OPERATION = 4_096;

export type OperationMeter = ValueMeter | "referencedIdsPerOperation";

export type OperationResult =
  | { readonly status: "valid"; readonly type: OperationType }
  | {
      readonly status: "rejected";
      readonly code: OperationRejection;
      readonly meter?: OperationMeter;
    };

/**
 * What one operation costs a push, accumulated as it is decoded.
 *
 * Gathered during decoding rather than from a decoded tree afterwards, because the point of these
 * meters is to stop before the work is done: a push that would exceed its bound must be refused
 * before the bytes it declares are turned into anything.
 */
export type Workload = {
  /** Container addresses this operation touched, as their canonical hex. */
  readonly containers: Set<string>;
  valueNodes: number;
  referencedIds: number;
  textScalars: number;
};

export const emptyWorkload = (): Workload => ({
  containers: new Set(),
  valueNodes: 0,
  referencedIds: 0,
  textScalars: 0,
});

const hexOf = (bytes: Uint8Array): string =>
  Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");

/** Every node of a decoded value, container references included — they are values too. */
const countValue = (value: CrdtValue, work: Workload): void => {
  work.valueNodes += 1;
  if (value.kind === "container") {
    work.containers.add(hexOf(value.operationId));
    return;
  }
  if (value.kind === "array") for (const item of value.items) countValue(item, work);
  if (value.kind === "object") for (const entry of value.entries) countValue(entry.value, work);
};

/**
 * Root or one dynamic container; a dynamic address carries the container's own identity.
 *
 * An unrecognised marker is `unknownTag`, matching the container kind and the mark affinity. The
 * corpus is not uniform about this — a nullable presence marker with the same two legal values
 * refuses as `nonCanonical` — but both reference subjects already answer `unknownTag` here, and a
 * third implementation is no place to redefine a code.
 */
const readAddress = (reader: ByteReader, work?: Workload): Uint8Array | null => {
  const marker = reader.byte();
  if (marker === 0x00) {
    work?.containers.add("00");
    return null;
  }
  if (marker !== 0x01) refuse("unknownTag");
  const containerId = reader.take(OPERATION_ID_BYTES);
  if (containerId.subarray(0, ACTOR_BYTES).every((byte) => byte === 0)) refuse("zeroActor");
  work?.containers.add(hexOf(containerId));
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
const readScalarIds = (reader: ByteReader, work?: Workload): Uint8Array[] => {
  const count = reader.vu32();
  // Checked on the declared count, before a single identity is read: a push must not be able to
  // make a decoder allocate for items it never carried.
  if (count > MAX_REFERENCED_IDS_PER_OPERATION) {
    refuse("limitExceeded", "referencedIdsPerOperation" as ValueMeter);
  }
  if (work !== undefined) work.referencedIds += count;
  if (count === 0) refuse("nonCanonical");
  const scalars: Uint8Array[] = [];
  let previous: Uint8Array | undefined;
  for (let index = 0; index < count; index += 1) {
    const scalar = reader.take(SCALAR_ID_BYTES);
    scalars.push(scalar);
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
  return scalars;
};

/** Two bits: bit one expands the start, bit zero expands the end. No third spelling. */
const readAffinity = (reader: ByteReader): number => {
  const affinity = reader.byte();
  if (affinity > 0b11) refuse("unknownTag");
  return affinity;
};

const readPayload = (
  reader: ByteReader,
  type: OperationType,
  work?: Workload,
): AuthoredOperation => {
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

  const address = readAddress(reader, work);
  const counted = (value: CrdtValue): CrdtValue => {
    if (work !== undefined) countValue(value, work);
    return value;
  };
  const operationId = (): Uint8Array => reader.take(OPERATION_ID_BYTES);

  switch (type) {
    case "registerAssign":
    case "setAdd":
    case "setRetract":
      return { type, address, value: counted(readValue(reader)) };
    case "countAdd":
      // A bare signed magnitude, not a tagged value: the container already says the delta is an
      // integer, so a value tag would be a second statement of the same thing.
      return { type, address, delta: readBigint(reader) };
    case "mapAssign": {
      const key = readString(reader);
      return { type, address, key, value: counted(readValue(reader)) };
    }
    case "mapRetract":
      return { type, address, key: readString(reader) };
    case "sequenceInsert": {
      const after = readOptional(reader, operationId);
      return { type, address, after, value: counted(readValue(reader)) };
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
      // Unicode scalars, not UTF-8 bytes: the bound is on characters a merge has to place.
      if (work !== undefined) work.textScalars += [...new TextDecoder().decode(text)].length;
      return { type, address, after, text };
    }
    case "textRetract":
      return { type, address, scalarIds: readScalarIds(reader, work) };
    case "textMarkAssign": {
      const scalarIds = readScalarIds(reader, work);
      const key = readString(reader);
      const value = counted(readValue(reader));
      return { type, address, scalarIds, key, value, affinity: readAffinity(reader) };
    }
    case "textMarkRetract": {
      const scalarIds = readScalarIds(reader, work);
      const key = readString(reader);
      return { type, address, scalarIds, key, affinity: readAffinity(reader) };
    }
    case "treeInsert": {
      const parent = readOptional(reader, operationId);
      const after = readOptional(reader, operationId);
      return { type, address, parent, after, value: counted(readValue(reader)) };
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

/**
 * Reads one operation from a shared reader, leaving it positioned after that operation.
 *
 * Operations inside a group are concatenated rather than length-prefixed, so their widths are
 * known only by decoding them: a group body is read by calling this once per declared operation.
 */
export function readOperation(reader: ByteReader, work?: Workload): OperationType {
  return readAuthored(reader, work).type;
}

/** The same read, keeping what it decoded. */
export function readAuthored(reader: ByteReader, work?: Workload): AuthoredOperation {
  const tag = reader.byte();
  const type = OPERATION_TYPES[tag];
  if (type === undefined) refuse("unknownTag");
  return readPayload(reader, type, work);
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
