import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { decodeGroupPrelude, GROUP_PRELUDE_BYTES } from "../../src/kernel/codec.js";
import { decodeOperation } from "../../src/kernel/operation.js";
import { decodeValue, valuesEqual } from "../../src/kernel/value.js";

/**
 * Drives the production prelude decoder against the corpus that specifies it.
 *
 * The corpus does not only say which byte strings are refused; several cases exist to fix the
 * order in which two faults are reported for bytes carrying both, so this executes every case
 * rather than sampling.
 */
const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../protocol/crdt/v1/production-codec/prelude.json", import.meta.url),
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
    new URL("../../../../protocol/crdt/v1/production-codec/value.json", import.meta.url),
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
    new URL("../../../../protocol/crdt/v1/production-codec/operation.json", import.meta.url),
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
