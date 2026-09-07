import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { decodeGroupPrelude, GROUP_PRELUDE_BYTES } from "../../../src/kernel/codec.js";
import { decodeBundle } from "../../../src/kernel/bundle.js";
import { decodeOperation } from "../../../src/kernel/operation.js";
import { decodeValue, valuesEqual } from "../../../src/kernel/value.js";

/**
 * Drives the production prelude decoder against the corpus that specifies it.
 *
 * The corpus does not only say which byte strings are refused; several cases exist to fix the
 * order in which two faults are reported for bytes carrying both, so this executes every case
 * rather than sampling.
 */
const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/production-codec/prelude.json", import.meta.url),
    "utf8",
  ),
) as {
  preludeBytes: number;
  cases: {
    name: string;
    preludeHex: string;
    enclosingFrameBytes: number;
    expected: Record<string, unknown>;
  }[];
};

const bytes = (hex: string): Uint8Array =>
  Uint8Array.from(hex.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

describe("CGRP/v1 group prelude", () => {
  it("agrees with the corpus on the prelude's width", () => {
    expect(GROUP_PRELUDE_BYTES).toBe(corpus.preludeBytes);
  });

  it("decodes or refuses every corpus case, with its exact code", () => {
    expect(corpus.cases.length).toBeGreaterThan(0);
    for (const testCase of corpus.cases) {
      expect(
        decodeGroupPrelude(bytes(testCase.preludeHex), testCase.enclosingFrameBytes),
        testCase.name,
      ).toEqual(testCase.expected);
    }
  });
});

const values = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/production-codec/value.json", import.meta.url),
    "utf8",
  ),
) as {
  cases: { name: string; inputHex: string; expected: Record<string, unknown> }[];
  equality: { name: string; leftHex: string; rightHex: string; equal: boolean }[];
};

describe("production value body codec", () => {
  it("decodes or refuses every corpus case, with its exact key or code", () => {
    expect(values.cases.length).toBeGreaterThan(0);
    for (const testCase of values.cases) {
      const actual = decodeValue(bytes(testCase.inputHex));
      const compared =
        actual.status === "valid" ? { status: actual.status, key: actual.key } : actual;
      expect(compared, testCase.name).toEqual(testCase.expected);
    }
  });

  it("separates and equates values exactly as the corpus does", () => {
    for (const vector of values.equality) {
      const left = decodeValue(bytes(vector.leftHex));
      const right = decodeValue(bytes(vector.rightHex));
      expect(left.status, vector.name).toBe("valid");
      expect(right.status, vector.name).toBe("valid");
      // Compared structurally: the key is a diagnostic and the corpus carries a pair that proves
      // it can collapse two distinct structures onto one rendering.
      const equal =
        left.status === "valid" && right.status === "valid" && valuesEqual(left.value, right.value);
      expect(equal, vector.name).toBe(vector.equal);
    }
  });
});

const operations = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/production-codec/operation.json", import.meta.url),
    "utf8",
  ),
) as { cases: { name: string; inputHex: string; expected: Record<string, unknown> }[] };

describe("production operation codec", () => {
  it("decodes or refuses every corpus case, with its exact type or code", () => {
    expect(operations.cases.length).toBeGreaterThan(0);
    for (const testCase of operations.cases) {
      expect(decodeOperation(bytes(testCase.inputHex)), testCase.name).toEqual(testCase.expected);
    }
  });
});

const bundles = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/production-codec/bundle.json", import.meta.url),
    "utf8",
  ),
) as {
  valid: {
    name: string;
    frameHex: string;
    expectedFingerprintHex: string;
    expectedMembers: Record<string, unknown>[];
  }[];
  invalid: { name: string; frameHex: string; expected: string }[];
  perGroupBoundaryCases: {
    name: string;
    counter: string;
    groupBytes: number;
    expected: Record<string, unknown>;
  }[];
};

/**
 * Builds the frame a per-group boundary case describes.
 *
 * The corpus states these as a size and a counter rather than as hex, because a quarter-megabyte
 * frame written out would dwarf the file it lives in. One provisional member carries one group of
 * exactly the stated width, split across two byte-valued operations.
 */
const boundaryFrame = (groupBytes: number, counter: bigint): Uint8Array => {
  const payload = groupBytes - 75 - 12;
  const left = Math.floor(payload / 2);
  const vu32 = (value: number): Uint8Array => {
    const out: number[] = [];
    let rest = value;
    do {
      const byte = rest & 0x7f;
      rest >>>= 7;
      out.push(rest > 0 ? byte | 0x80 : byte);
    } while (rest > 0);
    return Uint8Array.from(out);
  };
  const operation = (length: number): Uint8Array =>
    Uint8Array.from([1, 0, 6, ...vu32(length), ...new Uint8Array(length)]);
  const body = Uint8Array.from([...operation(left), ...operation(payload - left)]);
  const group = new Uint8Array(75 + body.length);
  group.set(new TextEncoder().encode("CGRP"), 0);
  group[4] = 1;
  new DataView(group.buffer).setUint32(5, group.length);
  group[24] = 1;
  new DataView(group.buffer).setBigUint64(25, counter);
  group.fill(0x42, 41, 73);
  new DataView(group.buffer).setUint16(73, 2);
  group.set(body, 75);
  const member = Uint8Array.from([
    1,
    ...new Uint8Array(32),
    ...new Uint8Array(new Uint8Array(4).map(() => 0)),
    ...group,
  ]);
  new DataView(member.buffer).setUint32(33, group.length);
  const frame = new Uint8Array(11 + member.length);
  frame.set(new TextEncoder().encode("CBND"), 0);
  frame[4] = 1;
  new DataView(frame.buffer).setUint32(5, frame.length);
  new DataView(frame.buffer).setUint16(9, 1);
  frame.set(member, 11);
  return frame;
};

describe("CBND/v1 replay bundle", () => {
  it("derives the fingerprint and every member's lineage from the frame alone", async () => {
    expect(bundles.valid.length).toBeGreaterThan(0);
    for (const testCase of bundles.valid) {
      const actual = await decodeBundle(bytes(testCase.frameHex));
      expect(actual.status, testCase.name).toBe("valid");
      if (actual.status !== "valid") continue;
      expect(actual.fingerprintHex, testCase.name).toBe(testCase.expectedFingerprintHex);
      expect(actual.members, testCase.name).toEqual(testCase.expectedMembers);
    }
  });

  it("holds one group at the admission ceiling and refuses it one byte over", async () => {
    expect(bundles.perGroupBoundaryCases.length).toBeGreaterThan(0);
    for (const testCase of bundles.perGroupBoundaryCases) {
      const frame = boundaryFrame(testCase.groupBytes, BigInt(testCase.counter));
      expect(frame.length, testCase.name).toBe(48 + testCase.groupBytes);
      const actual = await decodeBundle(frame);
      const compared =
        actual.status === "valid"
          ? {
              status: actual.status,
              fingerprintHex: actual.fingerprintHex,
              members: actual.members,
            }
          : actual;
      expect(compared, testCase.name).toEqual(testCase.expected);
    }
  });

  it("refuses every invalid frame with its exact code", async () => {
    for (const testCase of bundles.invalid) {
      const actual = await decodeBundle(bytes(testCase.frameHex));
      expect(actual, testCase.name).toEqual({ status: "rejected", code: testCase.expected });
    }
  });
});
