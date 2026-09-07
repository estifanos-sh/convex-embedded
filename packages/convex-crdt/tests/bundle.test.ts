import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { buildPerGroupBoundaryFrame, decodeBundle, parseBundleCorpus } from "./support/bundle";

const corpus = parseBundleCorpus(
  JSON.parse(
    readFileSync(
      new URL("../../../protocol/crdt/v1/production-codec/bundle.json", import.meta.url),
      "utf8",
    ),
  ),
);

const concat = (...parts: Uint8Array[]): Uint8Array => {
  const result = new Uint8Array(parts.reduce((sum, part) => sum + part.length, 0));
  let offset = 0;
  for (const part of parts) {
    result.set(part, offset);
    offset += part.length;
  }
  return result;
};

const u16 = (value: number): Uint8Array => {
  const bytes = new Uint8Array(2);
  new DataView(bytes.buffer).setUint16(0, value);
  return bytes;
};

const u32 = (value: number): Uint8Array => {
  const bytes = new Uint8Array(4);
  new DataView(bytes.buffer).setUint32(0, value);
  return bytes;
};

const vu32 = (value: number): Uint8Array => {
  const bytes: number[] = [];
  do {
    let current = value & 0x7f;
    value >>>= 7;
    if (value !== 0) current |= 0x80;
    bytes.push(current);
  } while (value !== 0);
  return Uint8Array.from(bytes);
};

const group = (counter: number, operationCount = 1, exactBytes?: number): Uint8Array => {
  const ordinaryOperation = Uint8Array.of(1, 0, 0);
  let body: Uint8Array;
  if (exactBytes === undefined) {
    body = concat(...Array.from({ length: operationCount }, () => ordinaryOperation));
  } else {
    const payloadBytes = exactBytes - 78 - vu32(exactBytes - 80).length;
    body = concat(Uint8Array.of(1, 0, 6), vu32(payloadBytes), new Uint8Array(payloadBytes));
  }
  const bytes = new Uint8Array(75 + body.length);
  bytes.set(Uint8Array.of(0x43, 0x47, 0x52, 0x50, 1), 0);
  new DataView(bytes.buffer).setUint32(5, bytes.length);
  bytes[24] = 1;
  new DataView(bytes.buffer).setBigUint64(25, BigInt(counter));
  bytes.fill(0x42, 41, 73);
  new DataView(bytes.buffer).setUint16(73, operationCount);
  bytes.set(body, 75);
  return bytes;
};

const provisional = (ordinal: number): Uint8Array => {
  const digest = new Uint8Array(32);
  new DataView(digest.buffer).setUint32(28, ordinal);
  return concat(Uint8Array.of(1), digest);
};

const maximumFinal = (): Uint8Array => {
  const text = (length: number, byte: number): Uint8Array =>
    concat(vu32(length), new Uint8Array(length).fill(byte));
  return concat(Uint8Array.of(0), text(128, 0x74), text(128, 0x72), text(1024, 0x66));
};

const bundle = (members: Array<{ lineage: Uint8Array; group: Uint8Array }>): string => {
  const body = concat(
    ...members.map((member) => concat(member.lineage, u32(member.group.length), member.group)),
  );
  return Buffer.from(
    concat(
      Uint8Array.of(0x43, 0x42, 0x4e, 0x44, 1),
      u32(11 + body.length),
      u16(members.length),
      body,
    ),
  ).toString("hex");
};

describe("CBND/v1 canonical CRDT bundle frame", () => {
  it("strictly rejects unregistered fixture fields", () => {
    const mutated = structuredClone(rawFixture()) as Record<string, unknown>;
    mutated.metrics = {};
    expect(() => parseBundleCorpus(mutated)).toThrow("fixture fields");

    const nested = structuredClone(rawFixture()) as {
      perGroupBoundaryCases: Array<Record<string, unknown>>;
    };
    nested.perGroupBoundaryCases[0]!.metrics = {};
    expect(() => parseBundleCorpus(nested)).toThrow("per-group boundary vector fields");

    const wrongCode = structuredClone(rawFixture()) as {
      perGroupBoundaryCases: Array<{ expected: { code?: string } }>;
    };
    wrongCode.perGroupBoundaryCases[1]!.expected.code = "invalidGroup";
    expect(() => parseBundleCorpus(wrongCode)).toThrow("per-group boundary rejected code");
  });

  for (const vector of corpus.valid) {
    it(vector.name, () => {
      expect(decodeBundle(vector.frameHex, corpus.limits)).toEqual({
        status: "valid",
        fingerprintHex: vector.expectedFingerprintHex,
        members: vector.expectedMembers,
      });
    });
  }

  for (const vector of corpus.invalid) {
    it(vector.name, () => {
      expect(decodeBundle(vector.frameHex, corpus.limits)).toEqual({
        status: "rejected",
        code: vector.expected,
      });
    });
  }

  for (const testCase of corpus.perGroupBoundaryCases) {
    it(testCase.name, () => {
      const frameHex = buildPerGroupBoundaryFrame(testCase);
      expect(frameHex.length / 2).toBe(48 + testCase.groupBytes);
      expect(decodeBundle(frameHex, corpus.limits)).toEqual(testCase.expected);
    });
  }

  it("rejects framing fields before member allocation", () => {
    const valid = corpus.valid[0]!.frameHex;
    expect(decodeBundle(`00${valid.slice(2)}`, corpus.limits)).toEqual({
      status: "rejected",
      code: "invalidMagic",
    });
    expect(decodeBundle(`${valid.slice(0, 8)}02${valid.slice(10)}`, corpus.limits)).toEqual({
      status: "rejected",
      code: "unsupportedVersion",
    });
    expect(decodeBundle(`${valid.slice(0, 10)}ffffffff${valid.slice(18)}`, corpus.limits)).toEqual({
      status: "rejected",
      code: "limitExceeded",
    });
    expect(decodeBundle(`${valid.slice(0, 10)}0000007c${valid.slice(18)}`, corpus.limits)).toEqual({
      status: "rejected",
      code: "declaredLengthMismatch",
    });
  });

  it("rejects unknown lineage tags, malformed UTF-8, and trailing bytes", () => {
    const valid = corpus.valid[0]!.frameHex;
    expect(decodeBundle(`${valid.slice(0, 22)}02${valid.slice(24)}`, corpus.limits)).toMatchObject({
      status: "rejected",
      code: "unknownLineageTag",
    });
    expect(decodeBundle(`${valid.slice(0, 26)}ff${valid.slice(28)}`, corpus.limits)).toMatchObject({
      status: "rejected",
      code: "invalidUtf8",
    });
    const withTrailing = `${valid.slice(0, 10)}0000007e${valid.slice(18)}00`;
    expect(decodeBundle(withTrailing, corpus.limits)).toMatchObject({
      status: "rejected",
      code: "trailingBytes",
    });
    expect(
      decodeBundle(
        bundle([
          {
            lineage: Uint8Array.of(0, 0, 1, 0x72, 1, 0x66),
            group: group(1),
          },
        ]),
        corpus.limits,
      ),
    ).toEqual({ status: "rejected", code: "emptyLineagePart" });
  });

  it("derives exact aggregate member, operation, lineage, raw-byte, and frame boundaries", () => {
    const shared = provisional(0);
    const members = Array.from({ length: 256 }, (_, index) => ({
      lineage: shared,
      group: group(index + 1, 4),
    }));
    expect(decodeBundle(bundle(members), corpus.limits)).toMatchObject({ status: "valid" });

    const tooManyMembers = `43424e44010000000b0101`;
    expect(decodeBundle(tooManyMembers, corpus.limits)).toEqual({
      status: "rejected",
      code: "limitExceeded",
    });
    const tooManyOperations = structuredClone(members);
    tooManyOperations[0] = { lineage: shared, group: group(1, 5) };
    expect(decodeBundle(bundle(tooManyOperations), corpus.limits)).toEqual({
      status: "rejected",
      code: "limitExceeded",
    });

    const exactLineages = Array.from({ length: 64 }, (_, index) => ({
      lineage: provisional(index),
      group: group(index + 1),
    }));
    expect(decodeBundle(bundle(exactLineages), corpus.limits)).toMatchObject({ status: "valid" });
    expect(
      decodeBundle(
        bundle([...exactLineages, { lineage: provisional(64), group: group(65) }]),
        corpus.limits,
      ),
    ).toEqual({ status: "rejected", code: "limitExceeded" });

    const exactRaw = Array.from({ length: 256 }, (_, index) => ({
      lineage: shared,
      group: group(index + 1, 1, 4096),
    }));
    expect(exactRaw.reduce((sum, member) => sum + member.group.length, 0)).toBe(1_048_576);
    expect(decodeBundle(bundle(exactRaw), corpus.limits)).toMatchObject({ status: "valid" });
    exactRaw[0] = { lineage: shared, group: group(1, 1, 4097) };
    expect(decodeBundle(bundle(exactRaw), corpus.limits)).toEqual({
      status: "rejected",
      code: "limitExceeded",
    });

    const largest = Array.from({ length: 256 }, (_, index) => ({
      lineage: maximumFinal(),
      group: group(index + 1, 1, 4096),
    }));
    const largestFrame = bundle(largest);
    expect(largestFrame.length / 2).toBe(corpus.limits.frameBytes);
    expect(decodeBundle(largestFrame, corpus.limits)).toMatchObject({ status: "valid" });
  });
});

function rawFixture(): unknown {
  return JSON.parse(
    readFileSync(
      new URL("../../../protocol/crdt/v1/production-codec/bundle.json", import.meta.url),
      "utf8",
    ),
  );
}
