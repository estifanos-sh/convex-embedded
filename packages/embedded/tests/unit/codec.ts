import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { decodeGroupPrelude, GROUP_PRELUDE_BYTES } from "../../src/kernel/codec.js";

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
