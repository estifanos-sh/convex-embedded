import type {
  CanonicalValue,
  ContainerKind,
  Group,
  Operation,
  ValuePathSegment,
} from "../../src/conformance.js";

export type BodyCodecErrorCode =
  | "declaredLengthMismatch"
  | "emptyGroup"
  | "invalidMagic"
  | "invalidUnicode"
  | "invalidUtf8"
  | "limitExceeded"
  | "nonCanonical"
  | "scalarOffsetOverflow"
  | "trailingBytes"
  | "truncated"
  | "unknownTag"
  | "unsupportedVersion"
  | "zeroActor";

type Rejected = {
  status: "rejected";
  code: BodyCodecErrorCode;
  meter?: string;
  allocations?: number;
};

type ValueOutcome = Rejected | { status: "valid"; key: string };
type OperationOutcome = Rejected | { status: "valid"; type: Operation["type"] };

export type BodyExpected =
  | Rejected
  | { status: "valid"; key?: string; type?: string; utf8Hex?: string };
export type ValueBodyCorpus = {
  format: "convex-crdt-production-value-vectors/v1";
  cases: Array<{ name: string; inputHex: string; expected: BodyExpected }>;
  authorStrings: Array<{ name: string; utf16Hex: string; expected: BodyExpected }>;
  equality: Array<{ name: string; leftHex: string; rightHex: string; equal: boolean }>;
};
export type OperationBodyCorpus = {
  format: "convex-crdt-production-operation-vectors/v1";
  cases: Array<{ name: string; inputHex: string; expected: BodyExpected }>;
  groupCases: Array<{ name: string; fullHex: string; expected: BodyExpected }>;
  semanticCases: Array<{
    name: string;
    rootKind: ContainerKind;
    fullHex: string;
    expected:
      | { status: "valid"; observation: unknown }
      | {
          status: "rejected";
          code: "invalidGroup";
          cause: "ownerMissing" | "ownerNotUnique";
        };
  }>;
};
export type WorkloadFieldLineage =
  | { kind: "final"; table: string; hostedRowId: string; field: string }
  | { kind: "provisional"; digestHex: string };
export type WorkloadBodyCorpus = {
  format: "convex-crdt-production-workload-vectors/v1";
  lineageKeyCases: Array<{
    name: string;
    fieldLineage: WorkloadFieldLineage;
    expectedKeyHex: string;
  }>;
  precedence: string[];
  pushCases: Array<{
    name: string;
    members: Array<{ fieldLineage: WorkloadFieldLineage; fullHex: string }>;
    expected:
      | { status: "valid"; metrics?: PushMetrics }
      | { status: "rejected"; code: "limitExceeded"; meter: keyof PushMetrics };
  }>;
  allocationCases: Array<{
    name: string;
    kind: "value" | "operation";
    inputHex: string;
    expected: BodyExpected;
  }>;
};
export type BodyCodecCorpus = ValueBodyCorpus | OperationBodyCorpus | WorkloadBodyCorpus;

const LIMITS = {
  arrayItems: 8192,
  canonicalValueNodesPerGroup: 8193,
  containersTouchedPerGroup: 64,
  encodedValueBytesPerValue: 196608,
  mapAndObjectKeyUtf8Bytes: 1024,
  objectEntries: 1024,
  operationsPerGroup: 256,
  referencedIdsPerGroup: 8192,
  rawGroupBytes: 262144,
  referencedIdsPerOperation: 4096,
  textScalarsPerGroup: 32768,
  textScalarsPerOperation: 32768,
  valueNesting: 16,
} as const;

const PUSH_LIMITS = {
  rawPushCrdtBytes: 1048576,
  groupsPerPush: 256,
  operationsPerPush: 1024,
  distinctFieldsPerPush: 64,
  distinctContainersPerPush: 64,
  canonicalValueNodesPerPush: 32768,
  referencedIdsPerPush: 16384,
  textScalarsPerPush: 131072,
  mergeWorkUnitsPerPush: 65536,
} as const;

export type PushMetrics = { -readonly [Meter in keyof typeof PUSH_LIMITS]: number };

function unicodeScalarCount(value: string): number {
  let count = 0;
  for (const _scalar of value) count += 1;
  return count;
}

export const PUSH_PRECEDENCE = Object.keys(PUSH_LIMITS) as Array<keyof typeof PUSH_LIMITS>;

const BODY_ERROR_CODES = new Set<BodyCodecErrorCode>([
  "declaredLengthMismatch",
  "emptyGroup",
  "invalidMagic",
  "invalidUnicode",
  "invalidUtf8",
  "limitExceeded",
  "nonCanonical",
  "scalarOffsetOverflow",
  "trailingBytes",
  "truncated",
  "unknownTag",
  "unsupportedVersion",
  "zeroActor",
]);
const CONTAINER_KINDS = new Set<ContainerKind>([
  "register",
  "count",
  "set",
  "map",
  "sequence",
  "text",
  "tree",
]);
const BODY_HEX = /^(?:[0-9a-f]{2})*$/u;

function bodyRecord(value: unknown, path: string): Record<string, unknown> {
  if (value === null || typeof value !== "object" || Array.isArray(value)) {
    throw new TypeError(`${path} must be an object`);
  }
  return value as Record<string, unknown>;
}

function bodyExact(value: Record<string, unknown>, keys: readonly string[], path: string): void {
  const expected = new Set(keys);
  for (const key of Object.keys(value)) {
    if (!expected.has(key)) throw new TypeError(`${path}.${key} is not allowed`);
  }
  for (const key of keys) {
    if (!Object.hasOwn(value, key)) throw new TypeError(`${path}.${key} is required but absent`);
  }
}

function bodyString(value: unknown, path: string): string {
  if (typeof value !== "string") throw new TypeError(`${path} must be a string`);
  return value;
}

function workloadFieldLineage(value: unknown, path: string): WorkloadFieldLineage {
  const lineage = bodyRecord(value, path);
  const kind = bodyString(lineage.kind, `${path}.kind`);
  if (kind === "final") {
    bodyExact(lineage, ["kind", "table", "hostedRowId", "field"], path);
    const fieldLineage = {
      kind,
      table: bodyString(lineage.table, `${path}.table`),
      hostedRowId: bodyString(lineage.hostedRowId, `${path}.hostedRowId`),
      field: bodyString(lineage.field, `${path}.field`),
    } as const;
    for (const [name, component] of Object.entries(fieldLineage).slice(1)) {
      if (new TextEncoder().encode(component).length === 0) {
        throw new TypeError(`${path}.${name} is empty`);
      }
    }
    return fieldLineage;
  }
  if (kind === "provisional") {
    bodyExact(lineage, ["kind", "digestHex"], path);
    const digestHex = bodyHex(lineage.digestHex, `${path}.digestHex`);
    if (digestHex.length !== 64) throw new TypeError(`${path}.digestHex must contain 32 bytes`);
    return { kind, digestHex };
  }
  throw new TypeError(`${path}.kind is unknown`);
}

function bodyHex(value: unknown, path: string): string {
  const parsed = bodyString(value, path);
  if (!BODY_HEX.test(parsed)) throw new TypeError(`${path} must be canonical lowercase byte hex`);
  return parsed;
}

function bodyUnsigned(value: unknown, path: string): number {
  if (typeof value !== "number" || !Number.isSafeInteger(value) || value < 0) {
    throw new TypeError(`${path} must be a non-negative safe integer`);
  }
  return value;
}

function bodyExpected(input: unknown, path: string): BodyExpected {
  const value = bodyRecord(input, path);
  if (value.status === "rejected") {
    const keys = ["status", "code"];
    if ("meter" in value) keys.push("meter");
    if ("allocations" in value) keys.push("allocations");
    bodyExact(value, keys, path);
    const code = bodyString(value.code, `${path}.code`) as BodyCodecErrorCode;
    if (!BODY_ERROR_CODES.has(code)) throw new TypeError(`${path}.code is unknown`);
    return {
      status: "rejected",
      code,
      ...(value.meter === undefined ? {} : { meter: bodyString(value.meter, `${path}.meter`) }),
      ...(value.allocations === undefined
        ? {}
        : { allocations: bodyUnsigned(value.allocations, `${path}.allocations`) }),
    };
  }
  if (value.status !== "valid") throw new TypeError(`${path}.status is unknown`);
  const detailKeys = ["key", "type", "utf8Hex"].filter((key) => key in value);
  if (detailKeys.length > 1) throw new TypeError(`${path} has more than one valid-result detail`);
  bodyExact(value, ["status", ...detailKeys], path);
  return {
    status: "valid",
    ...(value.key === undefined ? {} : { key: bodyString(value.key, `${path}.key`) }),
    ...(value.type === undefined ? {} : { type: bodyString(value.type, `${path}.type`) }),
    ...(value.utf8Hex === undefined ? {} : { utf8Hex: bodyHex(value.utf8Hex, `${path}.utf8Hex`) }),
  };
}

function bodyCases(input: unknown, path: string): ValueBodyCorpus["cases"] {
  if (!Array.isArray(input)) throw new TypeError(`${path} must be an array`);
  return input.map((inputCase, index) => {
    const itemPath = `${path}[${index}]`;
    const item = bodyRecord(inputCase, itemPath);
    bodyExact(item, ["name", "inputHex", "expected"], itemPath);
    return {
      name: bodyString(item.name, `${itemPath}.name`),
      inputHex: bodyHex(item.inputHex, `${itemPath}.inputHex`),
      expected: bodyExpected(item.expected, `${itemPath}.expected`),
    };
  });
}

export function parseBodyCodecCorpus(input: unknown): BodyCodecCorpus {
  const value = bodyRecord(input, "bodyCodec");
  if (value.format === "convex-crdt-production-value-vectors/v1") {
    bodyExact(value, ["format", "cases", "authorStrings", "equality"], "bodyCodec");
    if (!Array.isArray(value.authorStrings))
      throw new TypeError("bodyCodec.authorStrings must be an array");
    if (!Array.isArray(value.equality)) throw new TypeError("bodyCodec.equality must be an array");
    return {
      format: value.format,
      cases: bodyCases(value.cases, "bodyCodec.cases"),
      authorStrings: value.authorStrings.map((inputCase, index) => {
        const path = `bodyCodec.authorStrings[${index}]`;
        const item = bodyRecord(inputCase, path);
        bodyExact(item, ["name", "utf16Hex", "expected"], path);
        return {
          name: bodyString(item.name, `${path}.name`),
          utf16Hex: bodyHex(item.utf16Hex, `${path}.utf16Hex`),
          expected: bodyExpected(item.expected, `${path}.expected`),
        };
      }),
      equality: value.equality.map((inputCase, index) => {
        const path = `bodyCodec.equality[${index}]`;
        const item = bodyRecord(inputCase, path);
        bodyExact(item, ["name", "leftHex", "rightHex", "equal"], path);
        if (typeof item.equal !== "boolean") throw new TypeError(`${path}.equal must be boolean`);
        return {
          name: bodyString(item.name, `${path}.name`),
          leftHex: bodyHex(item.leftHex, `${path}.leftHex`),
          rightHex: bodyHex(item.rightHex, `${path}.rightHex`),
          equal: item.equal,
        };
      }),
    };
  }
  if (value.format === "convex-crdt-production-operation-vectors/v1") {
    bodyExact(value, ["format", "cases", "groupCases", "semanticCases"], "bodyCodec");
    if (!Array.isArray(value.groupCases))
      throw new TypeError("bodyCodec.groupCases must be an array");
    if (!Array.isArray(value.semanticCases))
      throw new TypeError("bodyCodec.semanticCases must be an array");
    return {
      format: value.format,
      cases: bodyCases(value.cases, "bodyCodec.cases"),
      groupCases: value.groupCases.map((inputCase, index) => {
        const path = `bodyCodec.groupCases[${index}]`;
        const item = bodyRecord(inputCase, path);
        bodyExact(item, ["name", "fullHex", "expected"], path);
        return {
          name: bodyString(item.name, `${path}.name`),
          fullHex: bodyHex(item.fullHex, `${path}.fullHex`),
          expected: bodyExpected(item.expected, `${path}.expected`),
        };
      }),
      semanticCases: value.semanticCases.map((inputCase, index) => {
        const path = `bodyCodec.semanticCases[${index}]`;
        const item = bodyRecord(inputCase, path);
        bodyExact(item, ["name", "rootKind", "fullHex", "expected"], path);
        const rootKind = bodyString(item.rootKind, `${path}.rootKind`) as ContainerKind;
        if (!CONTAINER_KINDS.has(rootKind)) throw new TypeError(`${path}.rootKind is unknown`);
        const expected = bodyRecord(item.expected, `${path}.expected`);
        if (expected.status === "valid") {
          bodyExact(expected, ["status", "observation"], `${path}.expected`);
        } else {
          bodyExact(expected, ["status", "code", "cause"], `${path}.expected`);
          if (expected.status !== "rejected")
            throw new TypeError(`${path}.expected.status is unknown`);
          if (expected.code !== "invalidGroup")
            throw new TypeError(`${path}.expected.code must be invalidGroup`);
          if (expected.cause !== "ownerMissing" && expected.cause !== "ownerNotUnique") {
            throw new TypeError(`${path}.expected.cause is unknown`);
          }
        }
        return {
          name: bodyString(item.name, `${path}.name`),
          rootKind,
          fullHex: bodyHex(item.fullHex, `${path}.fullHex`),
          expected: expected as OperationBodyCorpus["semanticCases"][number]["expected"],
        };
      }),
    };
  }
  if (value.format !== "convex-crdt-production-workload-vectors/v1") {
    throw new TypeError("bodyCodec.format is unsupported");
  }
  bodyExact(
    value,
    ["format", "lineageKeyCases", "precedence", "pushCases", "allocationCases"],
    "bodyCodec",
  );
  if (!Array.isArray(value.lineageKeyCases))
    throw new TypeError("bodyCodec.lineageKeyCases must be an array");
  if (!Array.isArray(value.precedence))
    throw new TypeError("bodyCodec.precedence must be an array");
  if (!Array.isArray(value.pushCases)) throw new TypeError("bodyCodec.pushCases must be an array");
  if (!Array.isArray(value.allocationCases))
    throw new TypeError("bodyCodec.allocationCases must be an array");
  const precedence = value.precedence.map((meter, index) =>
    bodyString(meter, `bodyCodec.precedence[${index}]`),
  );
  if (
    precedence.length !== PUSH_PRECEDENCE.length ||
    precedence.some((meter, index) => meter !== PUSH_PRECEDENCE[index])
  ) {
    throw new TypeError("bodyCodec.precedence must equal the ratified meter precedence");
  }
  return {
    format: value.format,
    lineageKeyCases: value.lineageKeyCases.map((inputCase, index) => {
      const path = `bodyCodec.lineageKeyCases[${index}]`;
      const item = bodyRecord(inputCase, path);
      bodyExact(item, ["name", "fieldLineage", "expectedKeyHex"], path);
      const expectedKeyHex = bodyHex(item.expectedKeyHex, `${path}.expectedKeyHex`);
      if (expectedKeyHex.length !== 64) {
        throw new TypeError(`${path}.expectedKeyHex must contain 32 bytes`);
      }
      return {
        name: bodyString(item.name, `${path}.name`),
        fieldLineage: workloadFieldLineage(item.fieldLineage, `${path}.fieldLineage`),
        expectedKeyHex,
      };
    }),
    precedence,
    pushCases: value.pushCases.map((inputCase, index) => {
      const path = `bodyCodec.pushCases[${index}]`;
      const item = bodyRecord(inputCase, path);
      bodyExact(item, ["name", "members", "expected"], path);
      if (!Array.isArray(item.members)) throw new TypeError(`${path}.members must be an array`);
      const expected = bodyRecord(item.expected, `${path}.expected`);
      if (expected.status === "valid") {
        const keys = expected.metrics === undefined ? ["status"] : ["status", "metrics"];
        bodyExact(expected, keys, `${path}.expected`);
        if (expected.metrics !== undefined) {
          const metrics = bodyRecord(expected.metrics, `${path}.expected.metrics`);
          bodyExact(metrics, PUSH_PRECEDENCE, `${path}.expected.metrics`);
          for (const meter of PUSH_PRECEDENCE) {
            metrics[meter] = bodyUnsigned(metrics[meter], `${path}.expected.metrics.${meter}`);
          }
        }
      } else {
        bodyExact(expected, ["status", "code", "meter"], `${path}.expected`);
        if (expected.status !== "rejected" || expected.code !== "limitExceeded") {
          throw new TypeError(`${path}.expected must be a valid measurement or limitExceeded`);
        }
        const meter = bodyString(expected.meter, `${path}.expected.meter`);
        if (!(meter in PUSH_LIMITS)) throw new TypeError(`${path}.expected.meter is unknown`);
      }
      return {
        name: bodyString(item.name, `${path}.name`),
        members: item.members.map((inputMember, memberIndex) => {
          const memberPath = `${path}.members[${memberIndex}]`;
          const member = bodyRecord(inputMember, memberPath);
          bodyExact(member, ["fieldLineage", "fullHex"], memberPath);
          return {
            fieldLineage: workloadFieldLineage(member.fieldLineage, `${memberPath}.fieldLineage`),
            fullHex: bodyHex(member.fullHex, `${memberPath}.fullHex`),
          };
        }),
        expected: expected as WorkloadBodyCorpus["pushCases"][number]["expected"],
      };
    }),
    allocationCases: value.allocationCases.map((inputCase, index) => {
      const path = `bodyCodec.allocationCases[${index}]`;
      const item = bodyRecord(inputCase, path);
      bodyExact(item, ["name", "kind", "inputHex", "expected"], path);
      if (item.kind !== "value" && item.kind !== "operation")
        throw new TypeError(`${path}.kind is unknown`);
      return {
        name: bodyString(item.name, `${path}.name`),
        kind: item.kind,
        inputHex: bodyHex(item.inputHex, `${path}.inputHex`),
        expected: bodyExpected(item.expected, `${path}.expected`),
      };
    }),
  };
}

class BodyError extends Error {
  constructor(
    readonly code: BodyCodecErrorCode,
    readonly meter?: string,
  ) {
    super(code);
  }
}

function fail(code: BodyCodecErrorCode, meter?: string): never {
  throw new BodyError(code, meter);
}

export function bytesFromBodyHex(value: string): Uint8Array {
  if (!/^(?:[0-9a-f]{2})*$/u.test(value))
    throw new TypeError("fixture hex must be lowercase bytes");
  return Uint8Array.from({ length: value.length / 2 }, (_, index) =>
    Number.parseInt(value.slice(index * 2, index * 2 + 2), 16),
  );
}

export function bodyBytesHex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

const hex = bodyBytesHex;

const BODY_SHA256_CONSTANTS = new Uint32Array([
  0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
  0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
  0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
  0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
  0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
  0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
  0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
  0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
]);

function bodyRotateRight(value: number, amount: number): number {
  return (value >>> amount) | (value << (32 - amount));
}

export function bodySha256(bytes: Uint8Array): Uint8Array {
  const paddedLength = Math.ceil((bytes.length + 9) / 64) * 64;
  const padded = new Uint8Array(paddedLength);
  padded.set(bytes);
  padded[bytes.length] = 0x80;
  const view = new DataView(padded.buffer);
  const bitLength = BigInt(bytes.length) * 8n;
  view.setUint32(paddedLength - 8, Number(bitLength >> 32n));
  view.setUint32(paddedLength - 4, Number(bitLength & 0xffff_ffffn));
  const state = new Uint32Array([
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
  ]);
  const words = new Uint32Array(64);
  for (let offset = 0; offset < paddedLength; offset += 64) {
    for (let index = 0; index < 16; index += 1) words[index] = view.getUint32(offset + index * 4);
    for (let index = 16; index < 64; index += 1) {
      const left = words[index - 15]!;
      const right = words[index - 2]!;
      const sigma0 = bodyRotateRight(left, 7) ^ bodyRotateRight(left, 18) ^ (left >>> 3);
      const sigma1 = bodyRotateRight(right, 17) ^ bodyRotateRight(right, 19) ^ (right >>> 10);
      words[index] = (words[index - 16]! + sigma0 + words[index - 7]! + sigma1) >>> 0;
    }
    let [a, b, c, d, e, f, g, h] = state;
    for (let index = 0; index < 64; index += 1) {
      const sigma1 = bodyRotateRight(e!, 6) ^ bodyRotateRight(e!, 11) ^ bodyRotateRight(e!, 25);
      const choice = (e! & f!) ^ (~e! & g!);
      const temporary1 =
        (h! + sigma1 + choice + BODY_SHA256_CONSTANTS[index]! + words[index]!) >>> 0;
      const sigma0 = bodyRotateRight(a!, 2) ^ bodyRotateRight(a!, 13) ^ bodyRotateRight(a!, 22);
      const majority = (a! & b!) ^ (a! & c!) ^ (b! & c!);
      const temporary2 = (sigma0 + majority) >>> 0;
      h = g;
      g = f;
      f = e;
      e = (d! + temporary1) >>> 0;
      d = c;
      c = b;
      b = a;
      a = (temporary1 + temporary2) >>> 0;
    }
    for (const [index, value] of [a, b, c, d, e, f, g, h].entries()) {
      state[index] = (state[index]! + value!) >>> 0;
    }
  }
  const output = new Uint8Array(32);
  const outputView = new DataView(output.buffer);
  for (const [index, value] of state.entries()) outputView.setUint32(index * 4, value);
  return output;
}

export function bodyConcat(...parts: Uint8Array[]): Uint8Array {
  const result = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    result.set(part, offset);
    offset += part.length;
  }
  return result;
}

export function bodyU32(value: number): Uint8Array {
  const result = new Uint8Array(4);
  new DataView(result.buffer).setUint32(0, value);
  return result;
}

function fieldLineageKey(lineage: WorkloadFieldLineage): Uint8Array {
  const encoder = new TextEncoder();
  const body =
    lineage.kind === "final"
      ? bodyConcat(
          bodyU32(encoder.encode(lineage.table).length),
          encoder.encode(lineage.table),
          bodyU32(encoder.encode(lineage.hostedRowId).length),
          encoder.encode(lineage.hostedRowId),
          bodyU32(encoder.encode(lineage.field).length),
          encoder.encode(lineage.field),
        )
      : bytesFromBodyHex(lineage.digestHex);
  return bodySha256(
    bodyConcat(
      encoder.encode("convex-crdt/field-lineage-key/v1\0"),
      Uint8Array.of(lineage.kind === "final" ? 0 : 1),
      bodyU32(body.length),
      body,
    ),
  );
}

export function deriveFieldLineageKeyFixture(lineage: WorkloadFieldLineage): string {
  return hex(fieldLineageKey(lineage));
}

function base64(bytes: Uint8Array): string {
  let binary = "";
  for (let offset = 0; offset < bytes.length; offset += 0x8000) {
    binary += String.fromCharCode(...bytes.subarray(offset, offset + 0x8000));
  }
  return globalThis.btoa(binary);
}

function actor(bytes: Uint8Array): string {
  if (bytes.every((byte) => byte === 0)) fail("zeroActor");
  return `a1_${hex(bytes)}`;
}

class Reader {
  cursor = 0;
  allocations = 0;
  canonicalValueNodes = 0;
  referencedIds = 0;
  textScalars = 0;
  readonly touchedContainers = new Set<string>();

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

  boundedCount(meter: keyof typeof LIMITS, minimumBytesPerItem = 0): number {
    const count = this.vu32();
    if (count > LIMITS[meter]) fail("limitExceeded", meter);
    if (count * minimumBytesPerItem > this.bytes.length - this.cursor) fail("truncated");
    return count;
  }

  string(
    limit?: { meter: "mapAndObjectKeyUtf8Bytes" },
    valueStart?: number,
  ): { text: string; bytes: Uint8Array } {
    const length = this.vu32();
    if (limit !== undefined && length > LIMITS[limit.meter]) fail("limitExceeded", limit.meter);
    if (
      valueStart !== undefined &&
      this.cursor - valueStart + length > LIMITS.encodedValueBytesPerValue
    ) {
      fail("limitExceeded", "encodedValueBytesPerValue");
    }
    const bytes = this.take(length);
    try {
      return { text: new TextDecoder("utf-8", { fatal: true }).decode(bytes), bytes };
    } catch {
      fail("invalidUtf8");
    }
  }

  fixedId(width: 24 | 25 | 27): string {
    const bytes = this.take(width);
    const actorId = actor(bytes.subarray(0, 16));
    const counter = new DataView(bytes.buffer, bytes.byteOffset + 16, 8).getBigUint64(0).toString();
    if (width === 24) return `${actorId}:${counter}`;
    const ordinal = bytes[24]!;
    if (width === 25) return `${actorId}:${counter}:${ordinal}`;
    const offset = new DataView(bytes.buffer, bytes.byteOffset + 25, 2).getUint16(0);
    if (offset >= 32768) fail("scalarOffsetOverflow");
    return `${actorId}:${counter}:${ordinal}/${offset}`;
  }

  nullable(width: 25 | 27): string | null {
    const marker = this.byte();
    if (marker === 0) return null;
    if (marker !== 1) fail("nonCanonical");
    return this.fixedId(width);
  }

  address(): string {
    const tag = this.byte();
    if (tag === 0) {
      this.touchContainer("field");
      return "field";
    }
    if (tag === 1) {
      const id = this.fixedId(25);
      this.touchContainer(id);
      return id;
    }
    fail("unknownTag");
  }

  touchContainer(id: string): void {
    this.touchedContainers.add(id);
    if (this.touchedContainers.size > LIMITS.containersTouchedPerGroup) {
      fail("limitExceeded", "containersTouchedPerGroup");
    }
  }

  bigint(): string {
    const descriptor = this.byte();
    if (descriptor === 0) return "0";
    if (descriptor === 0x80 || (descriptor > 0x20 && (descriptor < 0x81 || descriptor > 0xa0))) {
      fail("nonCanonical");
    }
    const negative = descriptor >= 0x81;
    const length = negative ? descriptor - 0x80 : descriptor;
    const magnitude = this.take(length);
    if (magnitude[0] === 0) fail("nonCanonical");
    let value = 0n;
    for (const byte of magnitude) value = (value << 8n) | BigInt(byte);
    return `${negative ? "-" : ""}${value}`;
  }

  value(
    depth = 0,
    path: ValuePathSegment[] = [],
  ): { key: string; value: CanonicalValue; refs: Array<{ id: string; path: ValuePathSegment[] }> } {
    const start = this.cursor;
    const tag = this.byte();
    if (tag > 9) fail("unknownTag");
    this.canonicalValueNodes += 1;
    if (this.canonicalValueNodes > LIMITS.canonicalValueNodesPerGroup) {
      fail("limitExceeded", "canonicalValueNodesPerGroup");
    }
    let result: ReturnType<Reader["value"]>;
    switch (tag) {
      case 0:
        result = { key: "null", value: { type: "null" }, refs: [] };
        break;
      case 1:
      case 2: {
        const value = tag === 2;
        result = { key: `boolean:${value}`, value: { type: "boolean", value }, refs: [] };
        break;
      }
      case 3: {
        const { text } = this.string(undefined, start);
        result = { key: `string:${text}`, value: { type: "string", value: text }, refs: [] };
        break;
      }
      case 4: {
        const value = this.bigint();
        result = { key: `bigint:${value}`, value: { type: "integer", value }, refs: [] };
        break;
      }
      case 5: {
        if (this.cursor - start + 8 > LIMITS.encodedValueBytesPerValue) {
          fail("limitExceeded", "encodedValueBytesPerValue");
        }
        const bits = hex(this.take(8));
        const raw = BigInt(`0x${bits}`);
        const isNaN =
          (raw & 0x7ff0_0000_0000_0000n) === 0x7ff0_0000_0000_0000n &&
          (raw & 0x000f_ffff_ffff_ffffn) !== 0n;
        if (isNaN && bits !== "7ff8000000000000") fail("nonCanonical");
        result = { key: `number:${bits}`, value: { type: "float", bits }, refs: [] };
        break;
      }
      case 6: {
        const length = this.vu32();
        if (this.cursor - start + length > LIMITS.encodedValueBytesPerValue) {
          fail("limitExceeded", "encodedValueBytesPerValue");
        }
        const bytes = this.take(length);
        result = {
          key: `bytes:${hex(bytes)}`,
          value: { type: "bytes", base64: base64(bytes) },
          refs: [],
        };
        break;
      }
      case 7: {
        if (this.cursor - start + 25 > LIMITS.encodedValueBytesPerValue) {
          fail("limitExceeded", "encodedValueBytesPerValue");
        }
        const id = this.fixedId(25);
        this.touchContainer(id);
        result = {
          key: `container:${hex(this.bytes.subarray(this.cursor - 25, this.cursor))}`,
          value: { type: "container", containerId: id, kind: "register" },
          refs: [{ id, path }],
        };
        break;
      }
      case 8: {
        if (depth >= LIMITS.valueNesting) fail("limitExceeded", "valueNesting");
        const count = this.boundedCount("arrayItems", 1);
        this.allocations += 1;
        const items: CanonicalValue[] = [];
        const keys: string[] = [];
        const refs: Array<{ id: string; path: ValuePathSegment[] }> = [];
        for (let index = 0; index < count; index += 1) {
          const item = this.value(depth + 1, [...path, { index: String(index) }]);
          items.push(item.value);
          keys.push(item.key);
          refs.push(...item.refs);
          if (this.cursor - start > LIMITS.encodedValueBytesPerValue) {
            fail("limitExceeded", "encodedValueBytesPerValue");
          }
        }
        result = { key: `array:[${keys.join(",")}]`, value: { type: "array", items }, refs };
        break;
      }
      case 9: {
        if (depth >= LIMITS.valueNesting) fail("limitExceeded", "valueNesting");
        const count = this.boundedCount("objectEntries", 2);
        this.allocations += 1;
        const entries: Array<{ key: string; value: CanonicalValue }> = [];
        const keys: string[] = [];
        const refs: Array<{ id: string; path: ValuePathSegment[] }> = [];
        let prior: Uint8Array | undefined;
        for (let index = 0; index < count; index += 1) {
          const key = this.string({ meter: "mapAndObjectKeyUtf8Bytes" });
          if (prior !== undefined && compareBytes(prior, key.bytes) >= 0) fail("nonCanonical");
          prior = key.bytes;
          const item = this.value(depth + 1, [...path, { key: key.text }]);
          entries.push({ key: key.text, value: item.value });
          keys.push(`${key.text}=${item.key}`);
          refs.push(...item.refs);
          if (this.cursor - start > LIMITS.encodedValueBytesPerValue) {
            fail("limitExceeded", "encodedValueBytesPerValue");
          }
        }
        result = { key: `object:{${keys.join(",")}}`, value: { type: "object", entries }, refs };
        break;
      }
      default:
        fail("unknownTag");
    }
    if (this.cursor - start > LIMITS.encodedValueBytesPerValue) {
      fail("limitExceeded", "encodedValueBytesPerValue");
    }
    return result;
  }

  scalarList(): string[] {
    const count = this.boundedCount("referencedIdsPerOperation", 27);
    if (this.referencedIds + count > LIMITS.referencedIdsPerGroup) {
      fail("limitExceeded", "referencedIdsPerGroup");
    }
    this.referencedIds += count;
    this.allocations += 1;
    const values: string[] = [];
    let prior: Uint8Array | undefined;
    for (let index = 0; index < count; index += 1) {
      const start = this.cursor;
      const value = this.fixedId(27);
      const raw = this.bytes.subarray(start, this.cursor);
      if (prior !== undefined && compareBytes(prior, raw) >= 0) fail("nonCanonical");
      prior = raw;
      values.push(value);
    }
    return values;
  }
}

function compareBytes(left: Uint8Array, right: Uint8Array): number {
  const length = Math.min(left.length, right.length);
  for (let index = 0; index < length; index += 1) {
    const difference = left[index]! - right[index]!;
    if (difference !== 0) return difference;
  }
  return left.length - right.length;
}

function finish<T>(reader: Reader, read: () => T): T {
  const result = read();
  if (reader.cursor !== reader.bytes.length) fail("trailingBytes");
  return result;
}

function outcome<T>(reader: Reader, read: () => T): T | Rejected {
  try {
    return read();
  } catch (error) {
    if (!(error instanceof BodyError)) throw error;
    return { status: "rejected", code: error.code, ...(error.meter ? { meter: error.meter } : {}) };
  }
}

export function readValueFixture(inputHex: string): ValueOutcome {
  const reader = new Reader(bytesFromBodyHex(inputHex));
  return outcome(reader, () => ({
    status: "valid",
    key: finish(reader, () => reader.value()).key,
  }));
}

export function equalValueFixtures(leftHex: string, rightHex: string): boolean {
  const leftBytes = bytesFromBodyHex(leftHex);
  const rightBytes = bytesFromBodyHex(rightHex);
  const left = new Reader(leftBytes);
  const right = new Reader(rightBytes);
  finish(left, () => left.value());
  finish(right, () => right.value());
  return compareBytes(leftBytes, rightBytes) === 0;
}

export function readOperationFixture(inputHex: string): OperationOutcome {
  const reader = new Reader(bytesFromBodyHex(inputHex));
  return outcome(reader, () => ({
    status: "valid",
    type: finish(reader, () => readOperation(reader)).type,
  }));
}

export function readAllocationFixture(
  kind: "value" | "operation",
  inputHex: string,
): ValueOutcome | OperationOutcome | Rejected {
  const reader = new Reader(bytesFromBodyHex(inputHex));
  const result = outcome(reader, () =>
    kind === "value"
      ? { status: "valid" as const, key: finish(reader, () => reader.value()).key }
      : { status: "valid" as const, type: finish(reader, () => readOperation(reader)).type },
  );
  return result.status === "rejected" ? { ...result, allocations: reader.allocations } : result;
}

export function readCompleteGroupFixture(
  fullHex: string,
): { status: "valid" } | (Rejected & { allocations: number }) {
  return readCompleteGroupBytesFixture(bytesFromBodyHex(fullHex));
}

export function readCompleteGroupBytesFixture(
  bytes: Uint8Array,
): { status: "valid" } | (Rejected & { allocations: number }) {
  const reader = new Reader(bytes);
  const result = outcome(reader, () => {
    const magic = reader.take(4);
    if (hex(magic) !== "43475250") fail("invalidMagic");
    if (reader.byte() !== 1) fail("unsupportedVersion");
    const declaredBytes = new DataView(
      reader.take(4).buffer,
      reader.bytes.byteOffset + reader.cursor - 4,
      4,
    ).getUint32(0);
    const groupId = reader.fixedId(24);
    reader.take(8);
    reader.take(32);
    const operationCountBytes = reader.take(2);
    const operationCount = new DataView(
      operationCountBytes.buffer,
      operationCountBytes.byteOffset,
      2,
    ).getUint16(0);

    if (declaredBytes < 75 || declaredBytes !== reader.bytes.length) {
      fail("declaredLengthMismatch");
    }
    if (operationCount === 0) fail("emptyGroup");
    if (operationCount > LIMITS.operationsPerGroup) {
      fail("limitExceeded", "operationsPerGroup");
    }
    if (reader.bytes.length > LIMITS.rawGroupBytes) fail("limitExceeded", "rawGroupBytes");
    if (operationCount > reader.bytes.length - reader.cursor) {
      fail("truncated");
    }

    if (operationCount !== 0) reader.allocations += 1;
    for (let ordinal = 0; ordinal < operationCount; ordinal += 1) {
      const operation = readOperation(reader);
      if (operation.type === "containerCreate") reader.touchContainer(`${groupId}:${ordinal}`);
    }
    if (reader.cursor !== reader.bytes.length) fail("trailingBytes");
    return { status: "valid" as const };
  });
  return result.status === "rejected" ? { ...result, allocations: reader.allocations } : result;
}

export function validateAuthorUtf16(
  utf16Hex: string,
): { status: "valid"; utf8Hex: string } | Rejected {
  const units = bytesFromBodyHex(utf16Hex);
  if (units.length % 2 !== 0)
    throw new TypeError("UTF-16 fixture must contain complete code units");
  let text = "";
  for (let index = 0; index < units.length; index += 2) {
    const unit = (units[index]! << 8) | units[index + 1]!;
    if (unit >= 0xd800 && unit <= 0xdbff) {
      if (index + 3 >= units.length) return { status: "rejected", code: "invalidUnicode" };
      const low = (units[index + 2]! << 8) | units[index + 3]!;
      if (low < 0xdc00 || low > 0xdfff) return { status: "rejected", code: "invalidUnicode" };
      text += String.fromCharCode(unit, low);
      index += 2;
    } else if (unit >= 0xdc00 && unit <= 0xdfff) {
      return { status: "rejected", code: "invalidUnicode" };
    } else text += String.fromCharCode(unit);
  }
  return { status: "valid", utf8Hex: hex(new TextEncoder().encode(text)) };
}

export function snapshotAuthorValue(
  input: unknown,
  isContainerRef: (value: object) => boolean = () => false,
): unknown {
  const active = new WeakSet<object>();
  const snapshot = (value: unknown): unknown => {
    if (
      value === null ||
      typeof value === "boolean" ||
      typeof value === "bigint" ||
      typeof value === "number"
    ) {
      return value;
    }
    if (typeof value === "string") {
      if (/\p{Surrogate}/u.test(value)) throw new TypeError("value contains unpaired UTF-16");
      return value;
    }
    if (typeof value !== "object") throw new TypeError("value contains an unsupported type");
    if (isContainerRef(value)) return value;
    if (value instanceof ArrayBuffer) {
      try {
        return new Uint8Array(value).slice().buffer;
      } catch {
        throw new TypeError("value contains a detached ArrayBuffer");
      }
    }
    if (ArrayBuffer.isView(value)) throw new TypeError("value contains a typed-array view");
    if (active.has(value)) throw new TypeError("value contains a cycle");
    active.add(value);
    try {
      if (Array.isArray(value)) {
        if (Object.getOwnPropertySymbols(value).length !== 0) {
          throw new TypeError("array contains a symbol key");
        }
        const keys = Object.keys(value);
        if (
          keys.length !== value.length ||
          keys.some((key, index) => key !== String(index)) ||
          Object.getOwnPropertyNames(value).length !== value.length + 1
        ) {
          throw new TypeError("array must be dense without extra properties");
        }
        return keys.map((key) => {
          const descriptor = Object.getOwnPropertyDescriptor(value, key)!;
          if (!("value" in descriptor)) throw new TypeError("array contains an accessor");
          return snapshot(descriptor.value);
        });
      }
      if (Object.getPrototypeOf(value) !== Object.prototype) {
        throw new TypeError("object must have the plain Object prototype");
      }
      if (Object.getOwnPropertySymbols(value).length !== 0) {
        throw new TypeError("object contains a symbol key");
      }
      const output = Object.create(null) as Record<string, unknown>;
      for (const key of Object.keys(value).sort((left, right) =>
        compareBytes(new TextEncoder().encode(left), new TextEncoder().encode(right)),
      )) {
        if (/\p{Surrogate}/u.test(key)) throw new TypeError("object key contains unpaired UTF-16");
        const descriptor = Object.getOwnPropertyDescriptor(value, key)!;
        if (!("value" in descriptor)) throw new TypeError("object contains an accessor");
        Object.defineProperty(output, key, {
          value: snapshot(descriptor.value),
          enumerable: true,
          configurable: false,
          writable: false,
        });
      }
      if (Object.getOwnPropertyNames(value).length !== Object.keys(value).length) {
        throw new TypeError("object contains a non-enumerable property");
      }
      return output;
    } finally {
      active.delete(value);
    }
  };
  return snapshot(input);
}

function readOperation(reader: Reader): {
  type: Operation["type"];
  operation?: Operation;
  refs: Array<{ id: string; path: ValuePathSegment[] }>;
} {
  const tag = reader.byte();
  if (tag === 0) {
    const kind = kindFromTag(reader.byte());
    return {
      type: "containerCreate",
      refs: [],
      operation: { type: "containerCreate", id: "", kind, owner: { operationId: "", path: [] } },
    };
  }
  if (tag === 0x11) {
    const groupId = reader.fixedId(24);
    const visible = reader.byte();
    if (visible > 1) fail("nonCanonical");
    return {
      type: "groupVisibilityAssign",
      refs: [],
      operation: { type: "groupVisibilityAssign", id: "", groupId, visible: visible === 1 },
    };
  }
  if (tag > 0x11) fail("unknownTag");
  const containerId = reader.address();
  const base = { id: "", containerId };
  switch (tag) {
    case 1: {
      const value = reader.value();
      return {
        type: "registerAssign",
        refs: value.refs,
        operation: { ...base, type: "registerAssign", value: value.value },
      };
    }
    case 2:
      return {
        type: "countAdd",
        refs: [],
        operation: { ...base, type: "countAdd", delta: reader.bigint() },
      };
    case 3:
    case 4: {
      const value = reader.value();
      const type = tag === 3 ? "setAdd" : "setRetract";
      return {
        type,
        refs: tag === 3 ? value.refs : [],
        operation: { ...base, type, value: value.value },
      };
    }
    case 5: {
      const key = reader.string({ meter: "mapAndObjectKeyUtf8Bytes" }).text;
      const value = reader.value();
      return {
        type: "mapAssign",
        refs: value.refs,
        operation: { ...base, type: "mapAssign", key, value: value.value },
      };
    }
    case 6:
      return {
        type: "mapRetract",
        refs: [],
        operation: {
          ...base,
          type: "mapRetract",
          key: reader.string({ meter: "mapAndObjectKeyUtf8Bytes" }).text,
        },
      };
    case 7: {
      const afterPositionId = reader.nullable(25);
      const value = reader.value();
      return {
        type: "sequenceInsert",
        refs: value.refs,
        operation: {
          ...base,
          type: "sequenceInsert",
          elementId: "",
          afterPositionId,
          value: value.value,
        },
      };
    }
    case 8:
      return {
        type: "sequenceMove",
        refs: [],
        operation: {
          ...base,
          type: "sequenceMove",
          elementId: reader.fixedId(25),
          afterPositionId: reader.nullable(25),
        },
      };
    case 9:
      return {
        type: "sequenceRetract",
        refs: [],
        operation: { ...base, type: "sequenceRetract", elementId: reader.fixedId(25) },
      };
    case 10: {
      const afterScalarId = reader.nullable(27);
      const text = reader.string().text;
      if (text.length === 0) fail("nonCanonical");
      const scalars = unicodeScalarCount(text);
      if (scalars > LIMITS.textScalarsPerOperation)
        fail("limitExceeded", "textScalarsPerOperation");
      if (reader.textScalars + scalars > LIMITS.textScalarsPerGroup)
        fail("limitExceeded", "textScalarsPerGroup");
      reader.textScalars += scalars;
      return {
        type: "textInsert",
        refs: [],
        operation: { ...base, type: "textInsert", afterScalarId, text },
      };
    }
    case 11:
      return {
        type: "textRetract",
        refs: [],
        operation: { ...base, type: "textRetract", scalarIds: reader.scalarList() },
      };
    case 12: {
      const scalarIds = reader.scalarList();
      if (scalarIds.length === 0) fail("nonCanonical");
      const key = reader.string({ meter: "mapAndObjectKeyUtf8Bytes" }).text;
      const value = reader.value();
      const affinityTag = reader.byte();
      if (affinityTag > 3) fail("unknownTag");
      const affinity = {
        start: (affinityTag & 2) === 0 ? "fixed" : "expand",
        end: (affinityTag & 1) === 0 ? "fixed" : "expand",
      } as const;
      return {
        type: "textMarkAssign",
        refs: value.refs,
        operation: {
          ...base,
          type: "textMarkAssign",
          scalarIds,
          key,
          value: value.value,
          affinity,
        },
      };
    }
    case 13: {
      const scalarIds = reader.scalarList();
      if (scalarIds.length === 0) fail("nonCanonical");
      const key = reader.string({ meter: "mapAndObjectKeyUtf8Bytes" }).text;
      const affinityTag = reader.byte();
      if (affinityTag > 3) fail("unknownTag");
      return {
        type: "textMarkRetract",
        refs: [],
        operation: {
          ...base,
          type: "textMarkRetract",
          scalarIds,
          key,
          affinity: {
            start: (affinityTag & 2) === 0 ? "fixed" : "expand",
            end: (affinityTag & 1) === 0 ? "fixed" : "expand",
          },
        },
      };
    }
    case 14: {
      const parentNodeId = reader.nullable(25);
      const afterPositionId = reader.nullable(25);
      const value = reader.value();
      return {
        type: "treeInsert",
        refs: value.refs,
        operation: {
          ...base,
          type: "treeInsert",
          nodeId: "",
          parentNodeId,
          afterPositionId,
          value: value.value,
        },
      };
    }
    case 15:
      return {
        type: "treeMove",
        refs: [],
        operation: {
          ...base,
          type: "treeMove",
          nodeId: reader.fixedId(25),
          parentNodeId: reader.nullable(25),
          afterPositionId: reader.nullable(25),
        },
      };
    case 16:
      return {
        type: "treeRetract",
        refs: [],
        operation: { ...base, type: "treeRetract", nodeId: reader.fixedId(25) },
      };
    default:
      fail("unknownTag");
  }
}

function kindFromTag(tag: number): ContainerKind {
  const kinds: ContainerKind[] = ["register", "count", "set", "map", "sequence", "text", "tree"];
  return kinds[tag] ?? fail("unknownTag");
}

export function meterPush(
  members: ReadonlyArray<{ fieldLineage: WorkloadFieldLineage; fullHex: string }>,
): { status: "valid"; metrics: PushMetrics } | Rejected {
  const metrics: PushMetrics = {
    rawPushCrdtBytes: 0,
    groupsPerPush: members.length,
    operationsPerPush: 0,
    distinctFieldsPerPush: 0,
    distinctContainersPerPush: 0,
    canonicalValueNodesPerPush: 0,
    referencedIdsPerPush: 0,
    textScalarsPerPush: 0,
    mergeWorkUnitsPerPush: 0,
  };
  const decoded = members.map((member) => ({
    ...member,
    bytes: bytesFromBodyHex(member.fullHex),
  }));
  metrics.rawPushCrdtBytes = decoded.reduce((sum, member) => sum + member.bytes.length, 0);
  for (const meter of ["rawPushCrdtBytes", "groupsPerPush"] as const) {
    if (metrics[meter] > PUSH_LIMITS[meter]) {
      return { status: "rejected", code: "limitExceeded", meter };
    }
  }

  const fields = new Set<string>();
  const containers = new Set<string>();
  let ownerPublicationOccurrences = 0;
  let treePlacementInspections = 0;
  try {
    for (const member of decoded) {
      const lineageKeyBytes = fieldLineageKey(member.fieldLineage);
      const lineageKey = hex(lineageKeyBytes);
      fields.add(lineageKey);
      const reader = new Reader(member.bytes);
      if (hex(reader.take(4)) !== "43475250") fail("invalidMagic");
      if (reader.byte() !== 1) fail("unsupportedVersion");
      const declaredBytes = new DataView(
        reader.take(4).buffer,
        reader.bytes.byteOffset + reader.cursor - 4,
        4,
      ).getUint32(0);
      const groupId = reader.fixedId(24);
      const epoch = reader.take(8);
      reader.take(32);
      const scope = hex(bodyConcat(lineageKeyBytes, epoch));
      const operationCountBytes = reader.take(2);
      const operationCount = new DataView(
        operationCountBytes.buffer,
        operationCountBytes.byteOffset,
        2,
      ).getUint16(0);
      if (declaredBytes < 75 || declaredBytes !== member.bytes.length) {
        fail("declaredLengthMismatch");
      }
      if (operationCount === 0) fail("emptyGroup");
      if (operationCount > LIMITS.operationsPerGroup) fail("limitExceeded", "operationsPerGroup");
      if (member.bytes.length > LIMITS.rawGroupBytes) fail("limitExceeded", "rawGroupBytes");
      if (operationCount > member.bytes.length - reader.cursor) {
        fail("truncated");
      }
      metrics.operationsPerPush += operationCount;
      for (let ordinal = 0; ordinal < operationCount; ordinal += 1) {
        const decodedOperation = readOperation(reader);
        if (decodedOperation.type === "containerCreate") {
          reader.touchContainer(`${groupId}:${ordinal}`);
        }
        ownerPublicationOccurrences += decodedOperation.refs.length;
        if (decodedOperation.type === "treeInsert" || decodedOperation.type === "treeMove") {
          treePlacementInspections += 1;
        }
      }
      if (reader.cursor !== reader.bytes.length) fail("trailingBytes");
      metrics.canonicalValueNodesPerPush += reader.canonicalValueNodes;
      metrics.referencedIdsPerPush += reader.referencedIds;
      metrics.textScalarsPerPush += reader.textScalars;
      for (const id of reader.touchedContainers) {
        containers.add(id === "field" ? `${scope}:field` : `${scope}:dynamic:${id}`);
      }
    }
  } catch (error) {
    if (!(error instanceof BodyError)) throw error;
    return { status: "rejected", code: error.code, ...(error.meter ? { meter: error.meter } : {}) };
  }
  metrics.distinctFieldsPerPush = fields.size;
  metrics.distinctContainersPerPush = containers.size;
  metrics.mergeWorkUnitsPerPush =
    metrics.groupsPerPush +
    metrics.operationsPerPush +
    metrics.canonicalValueNodesPerPush +
    metrics.referencedIdsPerPush +
    metrics.textScalarsPerPush +
    ownerPublicationOccurrences +
    treePlacementInspections;
  for (const meter of PUSH_PRECEDENCE) {
    if (metrics[meter] > PUSH_LIMITS[meter]) {
      return { status: "rejected", code: "limitExceeded", meter };
    }
  }
  return { status: "valid", metrics };
}

export function decodeSemanticGroup(
  fullHex: string,
  rootKind: ContainerKind,
):
  | {
      status: "valid";
      group: Group;
      containers: Array<{ id: string; kind: ContainerKind }>;
    }
  | {
      status: "rejected";
      code: "invalidGroup";
      cause: "ownerMissing" | "ownerNotUnique";
    } {
  const bytes = bytesFromBodyHex(fullHex);
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength);
  if (
    bytes.length < 75 ||
    hex(bytes.subarray(0, 5)) !== "4347525001" ||
    view.getUint32(5) !== bytes.length
  )
    fail("nonCanonical");
  const actorId = actor(bytes.subarray(9, 25));
  const counter = view.getBigUint64(25).toString();
  const groupId = `${actorId}:${counter}`;
  const reader = new Reader(bytes.subarray(75));
  const operations: Operation[] = [];
  const publications = new Map<string, Array<{ operationId: string; path: ValuePathSegment[] }>>();
  for (let ordinal = 0; ordinal < view.getUint16(73); ordinal += 1) {
    const decoded = readOperation(reader);
    const id = `${groupId}:${ordinal}`;
    const operation = decoded.operation!;
    operation.id = id;
    if (operation.type === "containerCreate") operation.id = id;
    if (operation.type === "containerCreate") reader.touchContainer(id);
    if (operation.type === "sequenceInsert") operation.elementId = id;
    if (operation.type === "treeInsert") operation.nodeId = id;
    for (const ref of decoded.refs) {
      const entries = publications.get(ref.id) ?? [];
      entries.push({ operationId: id, path: ref.path });
      publications.set(ref.id, entries);
    }
    operations.push(operation);
  }
  if (reader.cursor !== reader.bytes.length) fail("trailingBytes");
  const containers = [{ id: "field", kind: rootKind }];
  for (const operation of operations) {
    if (operation.type !== "containerCreate") continue;
    const owners = publications.get(operation.id) ?? [];
    if (owners.length === 0) {
      return { status: "rejected", code: "invalidGroup", cause: "ownerMissing" };
    }
    if (owners.length !== 1) {
      return { status: "rejected", code: "invalidGroup", cause: "ownerNotUnique" };
    }
    operation.owner = owners[0]!;
    containers.push({ id: operation.id, kind: operation.kind });
    for (const candidate of operations)
      replaceContainerKind(candidate, operation.id, operation.kind);
  }
  return {
    status: "valid",
    group: {
      id: groupId,
      actorId,
      counter,
      epoch: view.getBigUint64(33).toString(),
      dependencyGroupIds: [],
      operations,
    },
    containers,
  };
}

function replaceContainerKind(operation: Operation, id: string, kind: ContainerKind): void {
  if (!("value" in operation)) return;
  const visit = (value: CanonicalValue): void => {
    if (value.type === "container" && value.containerId === id) value.kind = kind;
    else if (value.type === "array") for (const item of value.items) visit(item);
    else if (value.type === "object") for (const entry of value.entries) visit(entry.value);
  };
  visit(operation.value);
}
