import {
  bodyConcat,
  bodyBytesHex,
  bodySha256,
  bodyU32,
  bytesFromBodyHex,
  deriveFieldLineageKeyFixture,
  readCompleteGroupBytesFixture,
  type WorkloadFieldLineage,
} from "./bodycodec";

export type BundleMember = {
  lineageKeyHex: string;
  scopeHex: string;
  groupIdHex: string;
  groupBytes: number;
  operations: number;
};

export type BundleOutcome =
  | { status: "valid"; fingerprintHex: string; members: BundleMember[] }
  | { status: "rejected"; code: string };

export type PerGroupBoundaryCase = {
  name: string;
  counter: string;
  groupBytes: number;
  expected: BundleOutcome;
};

type BundleCorpus = {
  format: "convex-crdt-production-bundle-v1";
  limits: {
    members: number;
    operations: number;
    rawGroupBytes: number;
    fieldLineages: number;
    frameBytes: number;
    tableBytes: number;
    hostedRowIdBytes: number;
    fieldBytes: number;
  };
  valid: Array<{
    name: string;
    frameHex: string;
    expectedFingerprintHex: string;
    expectedMembers: BundleMember[];
  }>;
  perGroupBoundaryCases: PerGroupBoundaryCase[];
  invalid: Array<{ name: string; frameHex: string; expected: string }>;
};

const decoder = new TextDecoder("utf-8", { fatal: true });
const encoder = new TextEncoder();

function fail(code: string): never {
  throw new TypeError(code);
}

const hex = bodyBytesHex;

export function parseBundleCorpus(input: unknown): BundleCorpus {
  if (input === null || typeof input !== "object" || Array.isArray(input)) fail("fixture");
  const value = input as Record<string, unknown>;
  const exact = (record: Record<string, unknown>, keys: string[], path: string): void => {
    if (Object.keys(record).sort().join("\0") !== [...keys].sort().join("\0")) fail(path);
  };
  exact(value, ["format", "limits", "valid", "perGroupBoundaryCases", "invalid"], "fixture fields");
  if (value.format !== "convex-crdt-production-bundle-v1") fail("fixture format");
  if (value.limits === null || typeof value.limits !== "object" || Array.isArray(value.limits))
    fail("fixture limits");
  exact(
    value.limits as Record<string, unknown>,
    [
      "members",
      "operations",
      "rawGroupBytes",
      "fieldLineages",
      "frameBytes",
      "tableBytes",
      "hostedRowIdBytes",
      "fieldBytes",
    ],
    "fixture limits fields",
  );
  for (const [key, limit] of Object.entries(value.limits))
    if (!Number.isSafeInteger(limit) || (limit as number) <= 0) fail(`fixture limit ${key}`);
  if (
    !Array.isArray(value.valid) ||
    !Array.isArray(value.perGroupBoundaryCases) ||
    !Array.isArray(value.invalid)
  )
    fail("fixture vectors");
  for (const vector of value.valid) {
    if (vector === null || typeof vector !== "object" || Array.isArray(vector))
      fail("valid vector");
    exact(
      vector as Record<string, unknown>,
      ["name", "frameHex", "expectedFingerprintHex", "expectedMembers"],
      "valid vector fields",
    );
  }
  for (const vector of value.perGroupBoundaryCases) {
    if (vector === null || typeof vector !== "object" || Array.isArray(vector))
      fail("per-group boundary vector");
    exact(
      vector as Record<string, unknown>,
      ["name", "counter", "groupBytes", "expected"],
      "per-group boundary vector fields",
    );
    const item = vector as Record<string, unknown>;
    if (
      typeof item.name !== "string" ||
      typeof item.counter !== "string" ||
      !/^(?:0|[1-9][0-9]*)$/.test(item.counter) ||
      BigInt(item.counter) > 0xffff_ffff_ffff_ffffn ||
      !Number.isSafeInteger(item.groupBytes) ||
      (item.groupBytes as number) < 81
    )
      fail("per-group boundary vector value");
    if (item.expected === null || typeof item.expected !== "object" || Array.isArray(item.expected))
      fail("per-group boundary expected");
    const expected = item.expected as Record<string, unknown>;
    if (expected.status === "valid") {
      exact(expected, ["status", "fingerprintHex", "members"], "per-group boundary valid fields");
      if (
        typeof expected.fingerprintHex !== "string" ||
        !/^[0-9a-f]{64}$/.test(expected.fingerprintHex) ||
        !Array.isArray(expected.members) ||
        expected.members.length !== 1
      )
        fail("per-group boundary valid value");
      for (const member of expected.members) {
        if (member === null || typeof member !== "object" || Array.isArray(member))
          fail("per-group boundary member");
        const record = member as Record<string, unknown>;
        exact(
          record,
          ["lineageKeyHex", "scopeHex", "groupIdHex", "groupBytes", "operations"],
          "per-group boundary member fields",
        );
        if (
          typeof record.lineageKeyHex !== "string" ||
          !/^[0-9a-f]{64}$/.test(record.lineageKeyHex) ||
          typeof record.scopeHex !== "string" ||
          !/^[0-9a-f]{80}$/.test(record.scopeHex) ||
          typeof record.groupIdHex !== "string" ||
          !/^[0-9a-f]{48}$/.test(record.groupIdHex) ||
          !Number.isSafeInteger(record.groupBytes) ||
          !Number.isSafeInteger(record.operations)
        )
          fail("per-group boundary member value");
      }
    } else if (expected.status === "rejected") {
      exact(expected, ["status", "code"], "per-group boundary rejected fields");
      if (expected.code !== "group:limitExceeded") fail("per-group boundary rejected code");
    } else {
      fail("per-group boundary expected status");
    }
  }
  for (const vector of value.invalid) {
    if (vector === null || typeof vector !== "object" || Array.isArray(vector))
      fail("invalid vector");
    exact(vector as Record<string, unknown>, ["name", "frameHex", "expected"], "invalid fields");
  }
  return input as BundleCorpus;
}

const bundleU16 = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value);
  return bytes;
};

const bundleU64 = (value: bigint): Uint8Array => {
  const bytes = new Uint8Array(8);
  new DataView(bytes.buffer).setBigUint64(0, value);
  return bytes;
};

const bundleVu32 = (value: number): Uint8Array => {
  const output: number[] = [];
  let remaining = value;
  do {
    let byte = remaining & 0x7f;
    remaining = Math.floor(remaining / 128);
    if (remaining !== 0) byte |= 0x80;
    output.push(byte);
  } while (remaining !== 0);
  return Uint8Array.from(output);
};

/** Builds the exact canonical one-member frame used to exercise the per-group admission edge. */
export function buildPerGroupBoundaryFrame(testCase: PerGroupBoundaryCase): string {
  const payloadBytes = testCase.groupBytes - 75 - 12;
  if (payloadBytes < 0) fail("per-group boundary size");
  const leftPayloadBytes = Math.floor(payloadBytes / 2);
  const rightPayloadBytes = payloadBytes - leftPayloadBytes;
  const operation = (length: number): Uint8Array =>
    bodyConcat(Uint8Array.of(1, 0, 6), bundleVu32(length), new Uint8Array(length));
  const body = bodyConcat(operation(leftPayloadBytes), operation(rightPayloadBytes));
  const group = new Uint8Array(75 + body.length);
  group.set(new TextEncoder().encode("CGRP"), 0);
  group[4] = 1;
  group.set(bodyU32(group.length), 5);
  group[24] = 1;
  group.set(bundleU64(BigInt(testCase.counter)), 25);
  group.fill(0x42, 41, 73);
  group.set(bundleU16(2), 73);
  group.set(body, 75);
  if (group.length !== testCase.groupBytes) fail("per-group boundary construction");

  const member = bodyConcat(Uint8Array.of(1), new Uint8Array(32), bodyU32(group.length), group);
  const frame = bodyConcat(
    new TextEncoder().encode("CBND"),
    Uint8Array.of(1),
    bodyU32(11 + member.length),
    bundleU16(1),
    member,
  );
  return hex(frame);
}

export function decodeBundle(frameHex: string, limits: BundleCorpus["limits"]): BundleOutcome {
  try {
    if (!/^(?:[0-9a-f]{2})+$/.test(frameHex)) fail("hex");
    const bytes = bytesFromBodyHex(frameHex);
    let cursor = 0;
    const take = (length: number): Uint8Array => {
      if (length > bytes.length - cursor) fail("truncated");
      const result = bytes.subarray(cursor, cursor + length);
      cursor += length;
      return result;
    };
    const byte = (): number => take(1)[0]!;
    const readU16 = (): number =>
      new DataView(take(2).buffer, bytes.byteOffset + cursor - 2, 2).getUint16(0);
    const readU32 = (): number =>
      new DataView(take(4).buffer, bytes.byteOffset + cursor - 4, 4).getUint32(0);
    const vu32 = (): number => {
      let value = 0;
      for (let index = 0; index < 5; index += 1) {
        const current = byte();
        if (index === 4 && (current & 0xf0) !== 0) fail("nonminimalVarint");
        value += (current & 0x7f) * 2 ** (index * 7);
        if ((current & 0x80) === 0) {
          if (index > 0 && (current & 0x7f) === 0) fail("nonminimalVarint");
          return value;
        }
      }
      return fail("nonminimalVarint");
    };
    const text = (maximum: number): string => {
      const length = vu32();
      if (length > maximum) fail("limitExceeded");
      const raw = take(length);
      let result: string;
      try {
        result = decoder.decode(raw);
      } catch {
        return fail("invalidUtf8");
      }
      if (encoder.encode(result).length !== length) fail("invalidUtf8");
      return result;
    };

    if (hex(take(4)) !== "43424e44") fail("invalidMagic");
    if (byte() !== 1) fail("unsupportedVersion");
    const declaredBytes = readU32();
    if (declaredBytes > limits.frameBytes) fail("limitExceeded");
    if (declaredBytes !== bytes.length) fail("declaredLengthMismatch");
    const count = readU16();
    if (count === 0) fail("emptyBundle");
    if (count > limits.members) fail("limitExceeded");

    const members: BundleMember[] = [];
    const identities = new Map<string, string>();
    const lineages = new Set<string>();
    let rawGroupBytes = 0;
    let operations = 0;
    for (let index = 0; index < count; index += 1) {
      const tag = byte();
      let lineage: WorkloadFieldLineage;
      if (tag === 0) {
        lineage = {
          kind: "final",
          table: text(limits.tableBytes),
          hostedRowId: text(limits.hostedRowIdBytes),
          field: text(limits.fieldBytes),
        };
        if (
          lineage.table.length === 0 ||
          lineage.hostedRowId.length === 0 ||
          lineage.field.length === 0
        )
          fail("emptyLineagePart");
      } else if (tag === 1) {
        lineage = { kind: "provisional", digestHex: hex(take(32)) };
      } else fail("unknownLineageTag");
      const groupLength = readU32();
      rawGroupBytes += groupLength;
      if (rawGroupBytes > limits.rawGroupBytes) fail("limitExceeded");
      const group = take(groupLength);
      const decoded = readCompleteGroupBytesFixture(group);
      if (decoded.status === "rejected") fail(`group:${decoded.code}`);
      if (new DataView(group.buffer, group.byteOffset + 5, 4).getUint32(0) !== groupLength)
        fail("groupLengthMismatch");
      const operationCount = new DataView(group.buffer, group.byteOffset + 73, 2).getUint16(0);
      operations += operationCount;
      if (operations > limits.operations) fail("limitExceeded");
      const lineageKeyHex = deriveFieldLineageKeyFixture(lineage);
      lineages.add(lineageKeyHex);
      if (lineages.size > limits.fieldLineages) fail("limitExceeded");
      const groupIdHex = hex(group.subarray(9, 33));
      const groupDigest = `${group.length}:${hex(bodySha256(group))}`;
      const identity = `${lineageKeyHex}:${groupIdHex}`;
      const previous = identities.get(identity);
      if (previous !== undefined)
        fail(previous === groupDigest ? "duplicateMember" : "identityConflict");
      identities.set(identity, groupDigest);
      members.push({
        lineageKeyHex,
        scopeHex: lineageKeyHex + hex(group.subarray(33, 41)),
        groupIdHex,
        groupBytes: groupLength,
        operations: operationCount,
      });
    }
    if (cursor !== bytes.length) fail("trailingBytes");
    const fingerprintHex = hex(
      bodySha256(
        bodyConcat(
          new TextEncoder().encode("convex-crdt/bundle-fingerprint/v1\0"),
          bodyU32(bytes.length),
          bytes,
        ),
      ),
    );
    return { status: "valid", fingerprintHex, members };
  } catch (error) {
    return { status: "rejected", code: error instanceof Error ? error.message : String(error) };
  }
}
