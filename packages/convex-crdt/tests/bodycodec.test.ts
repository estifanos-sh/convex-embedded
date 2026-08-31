import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import fc from "fast-check";
import { describe, expect, it } from "vitest";

import { parseScenario } from "../src/conformance.js";
import {
  bytesFromBodyHex,
  decodeSemanticGroup,
  deriveFieldLineageKeyFixture,
  equalValueFixtures,
  meterPush,
  parseBodyCodecCorpus,
  readAllocationFixture,
  readCompleteGroupBytesFixture,
  readCompleteGroupFixture,
  readOperationFixture,
  readValueFixture,
  snapshotAuthorValue,
  type OperationBodyCorpus,
  validateAuthorUtf16,
  type ValueBodyCorpus,
  type WorkloadBodyCorpus,
  type WorkloadFieldLineage,
} from "./support/bodycodec.js";
import { encodeGroup } from "./support/reference-codec.js";
import { evaluateReference } from "./support/reference.js";
import { SemanticSubject } from "./support/semantic-subject.js";

const protocol = new URL("../../../protocol/crdt/v1/production-codec/", import.meta.url);
const read = (path: string): unknown => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

const valueInput = read("value.json");
const operationInput = read("operation.json");
const workloadInput = read("workload.json");
const values = parseBodyCodecCorpus(valueInput) as ValueBodyCorpus;
const operations = parseBodyCodecCorpus(operationInput) as OperationBodyCorpus;
const workloads = parseBodyCodecCorpus(workloadInput) as WorkloadBodyCorpus;

function writeVu32(bytes: Uint8Array, offset: number, value: number): number {
  let remaining = value;
  do {
    const payload = remaining & 0x7f;
    remaining = Math.floor(remaining / 128);
    bytes[offset] = payload | (remaining === 0 ? 0 : 0x80);
    offset += 1;
  } while (remaining !== 0);
  return offset;
}

function vu32(value: number): Uint8Array {
  const bytes = new Uint8Array(5);
  const end = writeVu32(bytes, 0, value);
  return bytes.subarray(0, end);
}

function concatBytes(...parts: Uint8Array[]): Uint8Array {
  const output = new Uint8Array(parts.reduce((length, part) => length + part.length, 0));
  let cursor = 0;
  for (const part of parts) {
    output.set(part, cursor);
    cursor += part.length;
  }
  return output;
}

function u32(value: number): Uint8Array {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value);
  return bytes;
}

function sha256Hex(bytes: Uint8Array): string {
  return createHash("sha256").update(bytes).digest("hex");
}

function lineageParts(lineage: WorkloadFieldLineage, utf16Lengths = false) {
  const encoder = new TextEncoder();
  const body =
    lineage.kind === "final"
      ? concatBytes(
          ...[lineage.table, lineage.hostedRowId, lineage.field].flatMap((component) => {
            const bytes = encoder.encode(component);
            return [u32(utf16Lengths ? component.length : bytes.length), bytes];
          }),
        )
      : bytesFromBodyHex(lineage.digestHex);
  return {
    body,
    domain: encoder.encode("convex-crdt/field-lineage-key/v1\0"),
    kind: Uint8Array.of(lineage.kind === "final" ? 0 : 1),
  };
}

function completeGroup(body: Uint8Array, operationCount: number): Uint8Array {
  const bytes = new Uint8Array(75 + body.length);
  bytes.set([0x43, 0x47, 0x52, 0x50, 1], 0);
  new DataView(bytes.buffer).setUint32(5, bytes.length);
  bytes[24] = 1;
  bytes.fill(0x42, 41, 73);
  new DataView(bytes.buffer).setUint16(73, operationCount);
  bytes.set(body, 75);
  return bytes;
}

function fixedId(width: 25 | 27, counter: number): Uint8Array {
  const bytes = new Uint8Array(width);
  bytes[15] = 1;
  new DataView(bytes.buffer).setBigUint64(16, BigInt(counter));
  return bytes;
}

function rawBoundaryGroup(): Uint8Array {
  const bytes = new Uint8Array(262_144);
  bytes.set([0x43, 0x47, 0x52, 0x50, 1], 0);
  const view = new DataView(bytes.buffer);
  view.setUint32(5, bytes.length);
  bytes[24] = 1;
  bytes.fill(0x42, 41, 73);
  view.setUint16(73, 2);
  let cursor = 75;
  const writeBytesAssign = (length: number): void => {
    bytes[cursor++] = 1;
    bytes[cursor++] = 0;
    bytes[cursor++] = 6;
    cursor = writeVu32(bytes, cursor, length);
    cursor += length;
  };
  writeBytesAssign(196_604);
  writeBytesAssign(65_453);
  if (cursor !== bytes.length) throw new Error("raw boundary fixture arithmetic is wrong");
  return bytes;
}

describe("production body fixture grammar", () => {
  it("strictly rejects unknown and missing fields", () => {
    const unknownRoot = structuredClone(valueInput) as Record<string, unknown>;
    unknownRoot.escape = true;
    expect(() => parseBodyCodecCorpus(unknownRoot)).toThrow("escape is not allowed");

    const unknownExpected = structuredClone(valueInput) as ValueBodyCorpus & {
      cases: Array<ValueBodyCorpus["cases"][number] & { escape?: boolean }>;
    };
    unknownExpected.cases[0]!.expected = {
      ...unknownExpected.cases[0]!.expected,
      escape: true,
    } as never;
    expect(() => parseBodyCodecCorpus(unknownExpected)).toThrow("escape is not allowed");

    const missing = structuredClone(operationInput) as Record<string, unknown>;
    delete missing.cases;
    expect(() => parseBodyCodecCorpus(missing)).toThrow("cases is required but absent");

    const inheritedCases = Object.assign(
      Object.create({ cases: (operationInput as Record<string, unknown>).cases }),
      structuredClone(operationInput) as Record<string, unknown>,
    );
    delete inheritedCases.cases;
    expect(() => parseBodyCodecCorpus(inheritedCases)).toThrow("cases is required but absent");
  });

  it("rejects malformed workload precedence and metric domains", () => {
    const precedence = structuredClone(workloadInput) as WorkloadBodyCorpus;
    [precedence.precedence[1], precedence.precedence[2]] = [
      precedence.precedence[2]!,
      precedence.precedence[1]!,
    ];
    expect(() => parseBodyCodecCorpus(precedence)).toThrow("meter precedence");

    const fractional = structuredClone(workloadInput) as WorkloadBodyCorpus;
    const expected = fractional.pushCases.find(
      ({ expected }) => expected.status === "valid" && expected.metrics !== undefined,
    )?.expected;
    if (expected?.status !== "valid" || expected.metrics === undefined) {
      throw new Error("fixture must contain a measured valid push case");
    }
    expected.metrics.groupsPerPush = 1.5;
    expect(() => parseBodyCodecCorpus(fractional)).toThrow("non-negative safe integer");
  });
});

describe("production value body", () => {
  it("has the reviewed corpus discriminator", () => {
    expect(values.format).toBe("convex-crdt-production-value-vectors/v1");
  });

  for (const vector of values.cases) {
    it(vector.name, () => {
      expect(readValueFixture(vector.inputHex)).toEqual(vector.expected);
    });
  }

  for (const vector of values.authorStrings) {
    it(vector.name, () => {
      expect(validateAuthorUtf16(vector.utf16Hex)).toEqual(vector.expected);
    });
  }

  for (const vector of values.equality) {
    it(vector.name, () => {
      expect(equalValueFixtures(vector.leftHex, vector.rightHex)).toBe(vector.equal);
    });
  }

  it("snapshots safe author values without getters or prototype setters", () => {
    const bytes = new Uint8Array([1, 2, 3]).buffer;
    const input = { ["__proto__"]: "safe", nested: [bytes] };
    const copied = snapshotAuthorValue(input) as Record<string, unknown>;
    new Uint8Array(bytes)[0] = 9;
    expect(Object.getPrototypeOf(copied)).toBeNull();
    expect(copied.__proto__).toBe("safe");
    expect(new Uint8Array((copied.nested as Array<ArrayBuffer>)[0]!)).toEqual(
      new Uint8Array([1, 2, 3]),
    );

    let invoked = false;
    const accessor = Object.defineProperty({}, "value", {
      enumerable: true,
      get: () => {
        invoked = true;
        return 1;
      },
    });
    expect(() => snapshotAuthorValue(accessor)).toThrow("accessor");
    expect(invoked).toBe(false);
  });

  it("rejects unsafe author traversal shapes", () => {
    const cyclic: unknown[] = [];
    cyclic.push(cyclic);
    const sparse = Array.from({ length: 2 });
    sparse[1] = "present";
    const symbol = { value: 1 } as Record<PropertyKey, unknown>;
    symbol[Symbol("hidden")] = 2;
    for (const value of [
      cyclic,
      sparse,
      new Uint8Array([1]),
      Object.create({ inherited: true }),
      symbol,
      { value: undefined },
    ]) {
      expect(() => snapshotAuthorValue(value)).toThrow(TypeError);
    }

    const detached = new ArrayBuffer(1);
    structuredClone(detached, { transfer: [detached] });
    expect(() => snapshotAuthorValue(detached)).toThrow("detached ArrayBuffer");
  });
});

describe("production operation body", () => {
  it("has the reviewed corpus discriminator", () => {
    expect(operations.format).toBe("convex-crdt-production-operation-vectors/v1");
  });

  for (const vector of operations.cases) {
    it(vector.name, () => {
      expect(readOperationFixture(vector.inputHex)).toEqual(vector.expected);
    });
  }

  for (const vector of operations.groupCases) {
    it(`complete frame: ${vector.name}`, () => {
      expect(readCompleteGroupFixture(vector.fullHex)).toEqual(vector.expected);
    });
  }

  for (const vector of operations.semanticCases) {
    it(`${vector.name} agrees with the readable semantic subject`, () => {
      const decoded = decodeSemanticGroup(vector.fullHex, vector.rootKind);
      if (decoded.status === "rejected") {
        expect(decoded).toEqual(vector.expected);
        return;
      }
      const subject = new SemanticSubject("0", [{ id: "field", kind: vector.rootKind }]);
      const delivered = subject.deliver(encodeGroup(decoded.group));
      if (vector.expected.status === "rejected") {
        expect(delivered).toEqual({ status: "rejected", code: vector.expected.cause });
        return;
      }
      expect(delivered).toEqual({ status: "applied", activated: [] });
      const scenario = parseScenario({
        format: "convex-crdt-scenario/v1",
        law: "container.composition",
        name: vector.name,
        epoch: "0",
        containers: [{ id: "field", kind: vector.rootKind }],
        groups: [decoded.group],
        deliveries: [[decoded.group.id]],
        prefixes: [],
        expected: {},
      });
      expect(evaluateReference(scenario, [decoded.group.id])).toEqual(vector.expected.observation);
    });
  }

  it("accepts the exact raw-group and encoded-value boundaries and rejects raw one-over first", () => {
    const boundary = rawBoundaryGroup();
    expect(readCompleteGroupBytesFixture(boundary)).toEqual({ status: "valid" });
    const over = new Uint8Array(boundary.length + 1);
    over.set(boundary);
    new DataView(over.buffer).setUint32(5, over.length);
    expect(readCompleteGroupBytesFixture(over)).toEqual({
      status: "rejected",
      code: "limitExceeded",
      meter: "rawGroupBytes",
      allocations: 0,
    });
  });

  it("never throws or allocates proportionally for arbitrary short frames", () => {
    fc.assert(
      fc.property(fc.uint8Array({ maxLength: 2048 }), (body) => {
        const bytes = new Uint8Array(75 + body.length);
        bytes.set([0x43, 0x47, 0x52, 0x50, 0x01]);
        new DataView(bytes.buffer).setUint32(5, bytes.length);
        bytes[24] = 1;
        bytes.fill(0x42, 41, 73);
        new DataView(bytes.buffer).setUint16(73, 1);
        bytes.set(body, 75);
        const outcome = readCompleteGroupBytesFixture(bytes);
        if (outcome.status === "rejected") {
          expect(outcome.allocations).toBeLessThanOrEqual(bytes.length);
        }
      }),
      { numRuns: 1_000 },
    );
  });

  it("never throws for arbitrary complete-frame bytes or nonzero-offset views", () => {
    fc.assert(
      fc.property(
        fc.uint8Array({ maxLength: 2048 }),
        fc.integer({ min: 1, max: 64 }),
        (frame, prefix) => {
          expect(() => readCompleteGroupBytesFixture(frame)).not.toThrow();
          const storage = new Uint8Array(prefix + frame.length + 7);
          storage.set(frame, prefix);
          expect(() =>
            readCompleteGroupBytesFixture(storage.subarray(prefix, prefix + frame.length)),
          ).not.toThrow();
        },
      ),
      { numRuns: 1_000 },
    );
  });

  it("enforces every aggregate decoded group meter at its exact boundary", () => {
    const exactNodes = concatBytes(
      new Uint8Array([1, 0, 8]),
      vu32(8192),
      ...Array.from({ length: 8192 }, () => new Uint8Array([8, 0])),
    );
    expect(readCompleteGroupBytesFixture(completeGroup(exactNodes, 1))).toEqual({
      status: "valid",
    });
    const oneOverNodes = concatBytes(exactNodes, new Uint8Array([0]));
    oneOverNodes[oneOverNodes.length - 2] = 1;
    expect(readCompleteGroupBytesFixture(completeGroup(oneOverNodes, 1))).toMatchObject({
      status: "rejected",
      code: "limitExceeded",
      meter: "canonicalValueNodesPerGroup",
    });

    const referencedIds = concatBytes(
      ...Array.from({ length: 4096 }, (_, index) => fixedId(27, index + 1)),
    );
    const retract = concatBytes(new Uint8Array([11, 0]), vu32(4096), referencedIds);
    expect(readCompleteGroupBytesFixture(completeGroup(concatBytes(retract, retract), 2))).toEqual({
      status: "valid",
    });
    expect(
      readCompleteGroupBytesFixture(
        completeGroup(concatBytes(retract, retract, new Uint8Array([11, 0, 1]), fixedId(27, 1)), 3),
      ),
    ).toMatchObject({
      status: "rejected",
      code: "limitExceeded",
      meter: "referencedIdsPerGroup",
    });

    const insert = (length: number): Uint8Array =>
      concatBytes(new Uint8Array([10, 0, 0]), vu32(length), new Uint8Array(length).fill(0x61));
    const halfText = insert(16_384);
    expect(
      readCompleteGroupBytesFixture(completeGroup(concatBytes(halfText, halfText), 2)),
    ).toEqual({
      status: "valid",
    });
    expect(
      readCompleteGroupBytesFixture(completeGroup(concatBytes(halfText, halfText, insert(1)), 3)),
    ).toMatchObject({
      status: "rejected",
      code: "limitExceeded",
      meter: "textScalarsPerGroup",
    });

    const target = (counter: number): Uint8Array =>
      concatBytes(new Uint8Array([1, 1]), fixedId(25, counter), new Uint8Array([0]));
    const targets = Array.from({ length: 65 }, (_, index) => target(index + 1));
    expect(
      readCompleteGroupBytesFixture(completeGroup(concatBytes(...targets.slice(0, 64)), 64)),
    ).toEqual({ status: "valid" });
    expect(readCompleteGroupBytesFixture(completeGroup(concatBytes(...targets), 65))).toMatchObject(
      {
        status: "rejected",
        code: "limitExceeded",
        meter: "containersTouchedPerGroup",
      },
    );
  });
});

describe("production workload gate", () => {
  it("has the reviewed corpus discriminator", () => {
    expect(workloads.format).toBe("convex-crdt-production-workload-vectors/v1");
  });

  it("derives exact final and provisional FieldLineageKeyV1 vectors", () => {
    expect(workloads.lineageKeyCases).toHaveLength(2);
    for (const vector of workloads.lineageKeyCases) {
      expect(deriveFieldLineageKeyFixture(vector.fieldLineage), vector.name).toBe(
        vector.expectedKeyHex,
      );
    }
  });

  it("kills lineage hashes that omit framing or count UTF-16 code units", () => {
    const final = workloads.lineageKeyCases.find(
      ({ fieldLineage }) => fieldLineage.kind === "final",
    )!;
    const canonical = lineageParts(final.fieldLineage);
    const utf16 = lineageParts(final.fieldLineage, true);
    const label = new TextEncoder().encode(
      final.fieldLineage.kind === "final"
        ? `${final.fieldLineage.table}:${final.fieldLineage.hostedRowId}:${final.fieldLineage.field}`
        : final.fieldLineage.digestHex,
    );
    const mutants = {
      utf16ComponentLengths: sha256Hex(
        concatBytes(utf16.domain, utf16.kind, u32(utf16.body.length), utf16.body),
      ),
      omittedDomain: sha256Hex(
        concatBytes(canonical.kind, u32(canonical.body.length), canonical.body),
      ),
      omittedKind: sha256Hex(
        concatBytes(canonical.domain, u32(canonical.body.length), canonical.body),
      ),
      omittedBodyLength: sha256Hex(concatBytes(canonical.domain, canonical.kind, canonical.body)),
      labelShortcut: sha256Hex(
        concatBytes(canonical.domain, canonical.kind, u32(label.length), label),
      ),
    };
    expect(mutants).toEqual({
      utf16ComponentLengths: "64b66e9f19c4d12b72aabccf6b1b8db8141f33ec8b97ebeb9c180f8183b83bdf",
      omittedDomain: "049839e7baaca92d0a99376c19177eb17a0968f0145be69d8b0ecfeb148a3be6",
      omittedKind: "032363ea97859b8e2c0af5c5e64b7ce7aef1e3067323f23327444120971cfdb6",
      omittedBodyLength: "5e3e19db1d44e57d4bc20b3fc70d11e2fbcfb3397a1a75642b69d6443c3cd884",
      labelShortcut: "2f28daa895b972dd576541d1bebc8ed0162f9cfeeb4b15d4e629e6a2e3db3555",
    });
    expect(Object.values(mutants)).not.toContain(final.expectedKeyHex);

    const provisional = workloads.lineageKeyCases.find(
      ({ fieldLineage }) => fieldLineage.kind === "provisional",
    )!;
    const provisionalParts = lineageParts(provisional.fieldLineage);
    expect(
      sha256Hex(
        concatBytes(
          provisionalParts.domain,
          Uint8Array.of(0),
          u32(provisionalParts.body.length),
          provisionalParts.body,
        ),
      ),
    ).not.toBe(provisional.expectedKeyHex);
  });

  for (const vector of workloads.pushCases) {
    it(vector.name, () => {
      const actual = meterPush(vector.members);
      if (vector.expected.status === "valid" && vector.expected.metrics === undefined) {
        expect(actual.status).toBe("valid");
      } else {
        expect(actual).toEqual(vector.expected);
      }
    });
  }

  it("walks through every nested value layer when deriving push meters", () => {
    const vector = workloads.pushCases.find(({ name }) => name.startsWith("deep nested ref"))!;
    const member = vector.members[0]!;
    const nested = bytesFromBodyHex(member.fullHex);
    const withoutRef = nested.slice(0, nested.length - 25);
    withoutRef[withoutRef.length - 1] = 0;
    new DataView(withoutRef.buffer).setUint32(5, withoutRef.length);
    const fullHex = Array.from(withoutRef, (byte) => byte.toString(16).padStart(2, "0")).join("");
    expect(meterPush([{ ...member, fullHex }])).toMatchObject({
      status: "valid",
      metrics: {
        canonicalValueNodesPerPush: 17,
        distinctContainersPerPush: 1,
        mergeWorkUnitsPerPush: 19,
      },
    });
    expect(meterPush(vector.members)).toMatchObject({
      status: "valid",
      metrics: {
        canonicalValueNodesPerPush: 17,
        distinctContainersPerPush: 2,
        mergeWorkUnitsPerPush: 20,
      },
    });
  });

  for (const vector of workloads.allocationCases) {
    it(vector.name, () => {
      expect(readAllocationFixture(vector.kind, vector.inputHex)).toEqual(vector.expected);
    });
  }
});
