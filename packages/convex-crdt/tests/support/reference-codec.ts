import type {
  CanonicalValue,
  ContainerKind,
  Group,
  Operation,
  TextMarkAffinity,
  ValuePathSegment,
} from "../../src/conformance.js";
import { enforceNumber, measureGroup } from "./limits.js";

export type ReferenceCodecErrorCode =
  | "invalidMagic"
  | "unsupportedVersion"
  | "truncated"
  | "trailingBytes"
  | "nonCanonical"
  | "invalidUtf8"
  | "unknownTag";

export class ReferenceCodecError extends Error {
  readonly code: ReferenceCodecErrorCode;

  constructor(code: ReferenceCodecErrorCode, message: string) {
    super(message);
    this.name = "ReferenceCodecError";
    this.code = code;
  }
}

const MAGIC = [0x43, 0x43, 0x52, 0x44] as const;
const VERSION = 1;
const UNSIGNED = /^(0|[1-9][0-9]*)$/;
const DECIMAL = /^(0|-?[1-9][0-9]*)$/;
const ACTOR = /^[^:]+$/;
const GROUP_ID = /^[^:]+:(0|[1-9][0-9]*)$/;
const OP_ID = /^[^:]+:(0|[1-9][0-9]*):(0|[1-9][0-9]*)$/;
const SCALAR_ID = /^[^:]+:(0|[1-9][0-9]*):(0|[1-9][0-9]*)\/(0|[1-9][0-9]*)$/;
const FLOAT_BITS = /^[0-9a-f]{16}$/;
const UTF8 = new TextEncoder();
const UTF8_FATAL = new TextDecoder("utf-8", { fatal: true });

const KINDS = ["register", "count", "set", "map", "sequence", "text", "tree"] as const;
const OPERATION_TAGS = {
  containerCreate: 0,
  registerAssign: 1,
  countAdd: 2,
  setAdd: 3,
  setRetract: 4,
  mapAssign: 5,
  mapRetract: 6,
  sequenceInsert: 7,
  sequenceMove: 8,
  sequenceRetract: 9,
  textInsert: 10,
  textRetract: 11,
  textMarkAssign: 12,
  textMarkRetract: 13,
  treeInsert: 14,
  treeMove: 15,
  treeRetract: 16,
  groupVisibilityAssign: 17,
} as const;

function fail(code: ReferenceCodecErrorCode, message: string): never {
  throw new ReferenceCodecError(code, message);
}

function compareUtf8(left: string, right: string): number {
  const leftBytes = UTF8.encode(left);
  const rightBytes = UTF8.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

function requireCanonicalStrings(
  values: readonly string[],
  pattern: RegExp,
  subject: string,
): void {
  for (const value of values) {
    if (!pattern.test(value)) fail("nonCanonical", `${subject} contains an invalid identity`);
  }
  requireCanonicalOrder(values, subject);
}

function requireCanonicalOrder(values: readonly string[], subject: string): void {
  for (let index = 1; index < values.length; index += 1) {
    if (compareUtf8(values[index - 1]!, values[index]!) >= 0) {
      fail("nonCanonical", `${subject} is not strictly sorted by UTF-8 bytes`);
    }
  }
}

function requireString(value: string, subject: string): string {
  if (/\p{Surrogate}/u.test(value)) fail("nonCanonical", `${subject} contains a surrogate`);
  return value;
}

function requireMatching(value: string, pattern: RegExp, subject: string): string {
  requireString(value, subject);
  if (!pattern.test(value)) fail("nonCanonical", `${subject} is not canonical`);
  return value;
}

function requireNonempty(value: string, subject: string): string {
  requireString(value, subject);
  if (value.length === 0) fail("nonCanonical", `${subject} must not be empty`);
  return value;
}

function isCanonicalNan(bits: string): boolean {
  const numeric = BigInt(`0x${bits}`);
  const exponent = numeric & 0x7ff0000000000000n;
  const fraction = numeric & 0x000fffffffffffffn;
  return exponent !== 0x7ff0000000000000n || fraction === 0n || bits === "7ff8000000000000";
}

function decodeBase64(value: string): Uint8Array {
  try {
    if (btoa(atob(value)) !== value) fail("nonCanonical", "bytes value is not canonical base64");
    const binary = atob(value);
    return Uint8Array.from(binary, (character) => character.charCodeAt(0));
  } catch (error) {
    if (error instanceof ReferenceCodecError) throw error;
    return fail("nonCanonical", "bytes value is not canonical base64");
  }
}

function encodeBase64(value: Uint8Array): string {
  let binary = "";
  for (const byte of value) binary += String.fromCharCode(byte);
  return btoa(binary);
}

class Writer {
  readonly #bytes: number[] = [];

  byte(value: number): void {
    this.#bytes.push(value);
  }

  bytes(value: Uint8Array | readonly number[]): void {
    for (const byte of value) this.#bytes.push(byte);
  }

  u32(value: number): void {
    if (!Number.isSafeInteger(value) || value < 0 || value > 0xffff_ffff) {
      fail("nonCanonical", "length does not fit an unsigned 32-bit varint");
    }
    let remaining = value;
    do {
      const next = remaining % 128;
      remaining = Math.floor(remaining / 128);
      this.byte(remaining === 0 ? next : next | 0x80);
    } while (remaining !== 0);
  }

  string(value: string): void {
    const bytes = UTF8.encode(requireString(value, "string"));
    this.u32(bytes.length);
    this.bytes(bytes);
  }

  nullable(value: string | null, write: (value: string) => void): void {
    if (value === null) this.byte(0);
    else {
      this.byte(1);
      write(value);
    }
  }

  finish(): Uint8Array {
    return Uint8Array.from(this.#bytes);
  }
}

class Reader {
  #offset = 0;
  readonly bytes: Uint8Array;

  constructor(bytes: Uint8Array) {
    this.bytes = bytes;
  }

  get remaining(): number {
    return this.bytes.length - this.#offset;
  }

  peek(): number | undefined {
    return this.bytes[this.bytes.length - this.remaining];
  }

  byte(): number {
    const value = this.bytes[this.#offset];
    if (value === undefined) return fail("truncated", "group bytes end unexpectedly");
    this.#offset += 1;
    return value;
  }

  exact(length: number): Uint8Array {
    if (length > this.remaining) return fail("truncated", "length exceeds remaining group bytes");
    const start = this.#offset;
    this.#offset += length;
    return this.bytes.subarray(start, this.#offset);
  }

  u32(): number {
    let value = 0;
    let multiplier = 1;
    for (let index = 0; index < 5; index += 1) {
      const byte = this.byte();
      if (index === 4 && byte > 0x0f) {
        return fail("nonCanonical", "varint exceeds unsigned 32-bit range");
      }
      value += (byte & 0x7f) * multiplier;
      if ((byte & 0x80) === 0) {
        if (index > 0 && (byte & 0x7f) === 0) {
          return fail("nonCanonical", "varint is not minimally encoded");
        }
        return value;
      }
      multiplier *= 128;
    }
    return fail("nonCanonical", "varint exceeds five bytes");
  }

  count(minimumItemBytes = 1, limit?: string): number {
    const count = this.u32();
    if (limit !== undefined) enforceNumber(limit, count);
    if (count > Math.floor(this.remaining / minimumItemBytes)) {
      return fail("truncated", "collection count exceeds remaining group bytes");
    }
    return count;
  }

  string(limit?: string): string {
    const length = this.u32();
    if (limit !== undefined) enforceNumber(limit, length);
    const bytes = this.exact(length);
    try {
      return UTF8_FATAL.decode(bytes);
    } catch {
      return fail("invalidUtf8", "string is not valid UTF-8");
    }
  }

  nullable(read: () => string): string | null {
    const marker = this.byte();
    if (marker === 0) return null;
    if (marker === 1) return read();
    return fail("nonCanonical", "nullable marker must be zero or one");
  }

  done(): void {
    if (this.remaining !== 0) fail("trailingBytes", "group has trailing bytes");
  }
}

function writeMarkAffinity(writer: Writer, affinity: TextMarkAffinity | undefined): void {
  if (affinity === undefined) fail("nonCanonical", "text mark affinity is required");
  writer.byte((affinity.start === "expand" ? 2 : 0) | (affinity.end === "expand" ? 1 : 0));
}

function readMarkAffinity(reader: Reader): TextMarkAffinity {
  const affinity = reader.byte();
  if (affinity > 3) fail("unknownTag", "text mark affinity is unknown");
  return {
    start: (affinity & 2) === 0 ? "fixed" : "expand",
    end: (affinity & 1) === 0 ? "fixed" : "expand",
  };
}

function writeKind(writer: Writer, kind: ContainerKind): void {
  const tag = KINDS.indexOf(kind);
  if (tag < 0) fail("unknownTag", `unknown containerId kind ${kind as string}`);
  writer.byte(tag);
}

function readKind(reader: Reader): ContainerKind {
  const kind = KINDS[reader.byte()];
  if (kind === undefined) return fail("unknownTag", "unknown containerId kind tag");
  return kind;
}

function writeValue(writer: Writer, value: CanonicalValue): void {
  switch (value.type) {
    case "null":
      writer.byte(0);
      break;
    case "boolean":
      writer.byte(value.value ? 2 : 1);
      break;
    case "string":
      writer.byte(3);
      writer.string(value.value);
      break;
    case "integer":
      writer.byte(4);
      writer.string(requireMatching(value.value, DECIMAL, "integer value"));
      break;
    case "float": {
      writer.byte(5);
      const bits = requireMatching(value.bits, FLOAT_BITS, "float bits");
      if (!isCanonicalNan(bits)) fail("nonCanonical", "float uses a noncanonical NaN");
      for (let index = 0; index < bits.length; index += 2) {
        writer.byte(Number.parseInt(bits.slice(index, index + 2), 16));
      }
      break;
    }
    case "bytes": {
      writer.byte(6);
      const bytes = decodeBase64(value.base64);
      writer.u32(bytes.length);
      writer.bytes(bytes);
      break;
    }
    case "container":
      writer.byte(7);
      writer.string(requireMatching(value.containerId, OP_ID, "container value id"));
      writeKind(writer, value.kind);
      break;
    case "array":
      writer.byte(8);
      writer.u32(value.items.length);
      for (const item of value.items) writeValue(writer, item);
      break;
    case "object": {
      writer.byte(9);
      requireCanonicalOrder(
        value.entries.map(({ key }) => key),
        "object keys",
      );
      writer.u32(value.entries.length);
      for (const entry of value.entries) {
        writer.string(entry.key);
        writeValue(writer, entry.value);
      }
      break;
    }
  }
}

function readValue(reader: Reader, depth = 0): CanonicalValue {
  switch (reader.byte()) {
    case 0:
      return { type: "null" };
    case 1:
      return { type: "boolean", value: false };
    case 2:
      return { type: "boolean", value: true };
    case 3:
      return { type: "string", value: reader.string() };
    case 4:
      return { type: "integer", value: requireMatching(reader.string(), DECIMAL, "integer value") };
    case 5: {
      const bits = hexFromBytes(reader.exact(8));
      if (!isCanonicalNan(bits)) fail("nonCanonical", "float uses a noncanonical NaN");
      return { type: "float", bits };
    }
    case 6: {
      const length = reader.u32();
      enforceNumber("decodedByteStringBytesPerLeaf", length);
      return { type: "bytes", base64: encodeBase64(reader.exact(length)) };
    }
    case 7:
      return {
        type: "container",
        containerId: requireMatching(reader.string(), OP_ID, "container value id"),
        kind: readKind(reader),
      };
    case 8: {
      const nestedDepth = depth + 1;
      enforceNumber("valueNesting", nestedDepth);
      const items: CanonicalValue[] = [];
      for (let remaining = reader.count(1, "arrayItems"); remaining > 0; remaining -= 1) {
        items.push(readValue(reader, nestedDepth));
      }
      return { type: "array", items };
    }
    case 9: {
      const nestedDepth = depth + 1;
      enforceNumber("valueNesting", nestedDepth);
      const entries: { key: string; value: CanonicalValue }[] = [];
      for (let remaining = reader.count(2, "objectEntries"); remaining > 0; remaining -= 1) {
        entries.push({
          key: reader.string("mapAndObjectKeyUtf8Bytes"),
          value: readValue(reader, nestedDepth),
        });
      }
      requireCanonicalOrder(
        entries.map(({ key }) => key),
        "object keys",
      );
      return { type: "object", entries };
    }
    default:
      return fail("unknownTag", "unknown canonical value tag");
  }
}

function writeStringList(
  writer: Writer,
  values: readonly string[],
  pattern: RegExp,
  name: string,
): void {
  requireCanonicalStrings(values, pattern, name);
  writer.u32(values.length);
  for (const value of values) writer.string(value);
}

function readStringList(
  reader: Reader,
  pattern: RegExp,
  name: string,
  countLimit?: string,
): string[] {
  const values: string[] = [];
  for (let remaining = reader.count(1, countLimit); remaining > 0; remaining -= 1) {
    values.push(requireMatching(reader.string("identifierUtf8Bytes"), pattern, name));
  }
  requireCanonicalOrder(values, name);
  return values;
}

function writePath(writer: Writer, path: readonly ValuePathSegment[]): void {
  writer.u32(path.length);
  for (const segment of path) {
    if ("key" in segment) {
      writer.byte(0);
      writer.string(segment.key);
    } else {
      writer.byte(1);
      writer.string(requireMatching(segment.index, UNSIGNED, "value path index"));
    }
  }
}

function readPath(reader: Reader): ValuePathSegment[] {
  const path: ValuePathSegment[] = [];
  for (let remaining = reader.count(2, "valueNesting"); remaining > 0; remaining -= 1) {
    const tag = reader.byte();
    if (tag === 0) path.push({ key: reader.string("mapAndObjectKeyUtf8Bytes") });
    else if (tag === 1) {
      path.push({ index: requireMatching(reader.string(), UNSIGNED, "value path index") });
    } else return fail("unknownTag", "unknown value path segment tag");
  }
  return path;
}

function writeOperation(writer: Writer, operation: Operation, expectedId: string): void {
  if (operation.id !== expectedId) fail("nonCanonical", "operation id does not match its ordinal");
  writer.byte(OPERATION_TAGS[operation.type]);
  switch (operation.type) {
    case "containerCreate":
      writeKind(writer, operation.kind);
      writer.string(requireMatching(operation.owner.operationId, OP_ID, "owner operation"));
      writePath(writer, operation.owner.path);
      break;
    case "registerAssign":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writeValue(writer, operation.value);
      break;
    case "countAdd":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.string(requireMatching(operation.delta, DECIMAL, "count delta"));
      break;
    case "setAdd":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writeValue(writer, operation.value);
      break;
    case "setRetract":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writeValue(writer, operation.value);
      break;
    case "mapAssign":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.string(operation.key);
      writeValue(writer, operation.value);
      break;
    case "mapRetract":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.string(operation.key);
      break;
    case "sequenceInsert":
      if (operation.elementId !== operation.id) {
        fail("nonCanonical", "sequence elementId does not match its insertion id");
      }
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.nullable(operation.afterPositionId, (value) =>
        writer.string(requireMatching(value, OP_ID, "sequence placement")),
      );
      writeValue(writer, operation.value);
      break;
    case "sequenceMove":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.string(requireMatching(operation.elementId, OP_ID, "sequence elementId"));
      writer.nullable(operation.afterPositionId, (value) =>
        writer.string(requireMatching(value, OP_ID, "sequence placement")),
      );
      break;
    case "sequenceRetract":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.string(requireMatching(operation.elementId, OP_ID, "sequence elementId"));
      break;
    case "textInsert":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.nullable(operation.afterScalarId, (value) =>
        writer.string(requireMatching(value, SCALAR_ID, "text scalar")),
      );
      writer.string(requireNonempty(operation.text, "inserted text"));
      break;
    case "textRetract":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writeStringList(writer, operation.scalarIds, SCALAR_ID, "text scalar ids");
      break;
    case "textMarkAssign":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writeStringList(writer, operation.scalarIds, SCALAR_ID, "marked scalar ids");
      writer.string(operation.key);
      writeValue(writer, operation.value);
      writeMarkAffinity(writer, operation.affinity);
      break;
    case "textMarkRetract":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writeStringList(writer, operation.scalarIds, SCALAR_ID, "marked scalar ids");
      writer.string(operation.key);
      writeMarkAffinity(writer, operation.affinity);
      break;
    case "treeInsert":
      if (operation.nodeId !== operation.id)
        fail("nonCanonical", "tree nodeId does not match create id");
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.nullable(operation.parentNodeId, (value) =>
        writer.string(requireMatching(value, OP_ID, "tree parentNodeId")),
      );
      writer.nullable(operation.afterPositionId, (value) =>
        writer.string(requireMatching(value, OP_ID, "tree placement")),
      );
      writeValue(writer, operation.value);
      break;
    case "treeMove":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.string(requireMatching(operation.nodeId, OP_ID, "tree nodeId"));
      writer.nullable(operation.parentNodeId, (value) =>
        writer.string(requireMatching(value, OP_ID, "tree parentNodeId")),
      );
      writer.nullable(operation.afterPositionId, (value) =>
        writer.string(requireMatching(value, OP_ID, "tree placement")),
      );
      break;
    case "treeRetract":
      writer.string(requireNonempty(operation.containerId, "container id"));
      writer.string(requireMatching(operation.nodeId, OP_ID, "tree nodeId"));
      break;
    case "groupVisibilityAssign":
      writer.string(requireMatching(operation.groupId, GROUP_ID, "visibility groupId"));
      writer.byte(operation.visible ? 1 : 0);
      break;
  }
}

function readOperation(reader: Reader, id: string): Operation {
  switch (reader.byte()) {
    case 0:
      return {
        type: "containerCreate",
        id,
        kind: readKind(reader),
        owner: {
          operationId: requireMatching(reader.string(), OP_ID, "owner operation"),
          path: readPath(reader),
        },
      };
    case 1:
      return {
        type: "registerAssign",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        value: readValue(reader),
      };
    case 2:
      return {
        type: "countAdd",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        delta: requireMatching(reader.string(), DECIMAL, "count delta"),
      };
    case 3:
      return {
        type: "setAdd",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        value: readValue(reader),
      };
    case 4:
      return {
        type: "setRetract",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        value: readValue(reader),
      };
    case 5:
      return {
        type: "mapAssign",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        key: reader.string(),
        value: readValue(reader),
      };
    case 6:
      return {
        type: "mapRetract",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        key: reader.string(),
      };
    case 7:
      return {
        type: "sequenceInsert",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        elementId: id,
        afterPositionId: reader.nullable(() =>
          requireMatching(reader.string(), OP_ID, "sequence placement"),
        ),
        value: readValue(reader),
      };
    case 8:
      return {
        type: "sequenceMove",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        elementId: requireMatching(reader.string(), OP_ID, "sequence elementId"),
        afterPositionId: reader.nullable(() =>
          requireMatching(reader.string(), OP_ID, "sequence placement"),
        ),
      };
    case 9:
      return {
        type: "sequenceRetract",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        elementId: requireMatching(reader.string(), OP_ID, "sequence elementId"),
      };
    case 10:
      return {
        type: "textInsert",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        afterScalarId: reader.nullable(() =>
          requireMatching(reader.string(), SCALAR_ID, "text scalar"),
        ),
        text: requireNonempty(reader.string(), "inserted text"),
      };
    case 11:
      return {
        type: "textRetract",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        scalarIds: readStringList(reader, SCALAR_ID, "text scalar ids"),
      };
    case 12:
      return {
        type: "textMarkAssign",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        scalarIds: readStringList(reader, SCALAR_ID, "marked scalar ids"),
        key: reader.string(),
        value: readValue(reader),
        affinity: readMarkAffinity(reader),
      };
    case 13:
      return {
        type: "textMarkRetract",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        scalarIds: readStringList(reader, SCALAR_ID, "marked scalar ids"),
        key: reader.string(),
        affinity: readMarkAffinity(reader),
      };
    case 14:
      return {
        type: "treeInsert",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        nodeId: id,
        parentNodeId: reader.nullable(() =>
          requireMatching(reader.string(), OP_ID, "tree parentNodeId"),
        ),
        afterPositionId: reader.nullable(() =>
          requireMatching(reader.string(), OP_ID, "tree placement"),
        ),
        value: readValue(reader),
      };
    case 15:
      return {
        type: "treeMove",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        nodeId: requireMatching(reader.string(), OP_ID, "tree nodeId"),
        parentNodeId: reader.nullable(() =>
          requireMatching(reader.string(), OP_ID, "tree parentNodeId"),
        ),
        afterPositionId: reader.nullable(() =>
          requireMatching(reader.string(), OP_ID, "tree placement"),
        ),
      };
    case 16:
      return {
        type: "treeRetract",
        id,
        containerId: requireNonempty(reader.string(), "container id"),
        nodeId: requireMatching(reader.string(), OP_ID, "tree nodeId"),
      };
    case 17: {
      const groupId = requireMatching(reader.string(), GROUP_ID, "visibility groupId");
      const visible = reader.byte();
      if (visible !== 0 && visible !== 1)
        return fail("nonCanonical", "visibility must be zero or one");
      return { type: "groupVisibilityAssign", id, groupId, visible: visible === 1 };
    }
    default:
      return fail("unknownTag", "unknown operation tag");
  }
}

export function encodeGroup(group: Group): Uint8Array {
  requireMatching(group.actorId, ACTOR, "actorId");
  requireMatching(group.counter, UNSIGNED, "group counter");
  requireMatching(group.epoch, UNSIGNED, "epoch");
  if (group.id !== `${group.actorId}:${group.counter}`) {
    fail("nonCanonical", "group id does not match actorId and counter");
  }
  const writer = new Writer();
  writer.bytes(MAGIC);
  writer.byte(VERSION);
  writer.string(group.actorId);
  writer.string(group.counter);
  writer.string(group.epoch);
  writeStringList(writer, group.dependencyGroupIds, GROUP_ID, "dependencyGroupIds");
  writer.u32(group.operations.length);
  group.operations.forEach((operation, ordinal) =>
    writeOperation(writer, operation, `${group.actorId}:${group.counter}:${ordinal}`),
  );
  return writer.finish();
}

export function decodeGroup(bytes: Uint8Array): Group {
  enforceNumber("rawGroupBytes", bytes.byteLength);
  const reader = new Reader(bytes);
  for (const expected of MAGIC) {
    if (reader.byte() !== expected) fail("invalidMagic", "group magic is not CCRD");
  }
  if (reader.byte() !== VERSION) fail("unsupportedVersion", "group codec version is unsupported");
  const actorId = requireMatching(reader.string("actorUtf8Bytes"), ACTOR, "actorId");
  const counter = requireMatching(reader.string(), UNSIGNED, "group counter");
  const epoch = requireMatching(reader.string(), UNSIGNED, "epoch");
  const dependencyGroupIds = readStringList(
    reader,
    GROUP_ID,
    "dependencyGroupIds",
    "dependencyGroupIdsPerGroup",
  );
  const operations: Operation[] = [];
  for (let remaining = reader.count(1, "operationsPerGroup"); remaining > 0; remaining -= 1) {
    operations.push(readOperation(reader, `${actorId}:${counter}:${operations.length}`));
  }
  reader.done();
  const group = {
    id: `${actorId}:${counter}`,
    actorId,
    counter,
    epoch,
    dependencyGroupIds,
    operations,
  };
  measureGroup(group);
  return group;
}

export function hexFromBytes(bytes: Uint8Array): string {
  let result = "";
  for (const byte of bytes) result += byte.toString(16).padStart(2, "0");
  return result;
}

export function bytesFromHex(hex: string): Uint8Array {
  if (!/^(?:[0-9a-f]{2})*$/.test(hex)) fail("nonCanonical", "fixture hex is not canonical");
  const result = new Uint8Array(hex.length / 2);
  for (let index = 0; index < result.length; index += 1) {
    result[index] = Number.parseInt(hex.slice(index * 2, index * 2 + 2), 16);
  }
  return result;
}
