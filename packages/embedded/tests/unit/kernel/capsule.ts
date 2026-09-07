import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { decodeCapsule } from "../../../src/kernel/capsule.js";

type NodeRef = {
  family: string;
  codec: number;
  canonicalLength: number;
  rootHashHex: string;
};

const corpus = JSON.parse(
  readFileSync(
    new URL(
      "../../../../../protocol/crdt/v1/maintenance/normalized-capsule-v1.json",
      import.meta.url,
    ),
    "utf8",
  ),
) as {
  cases: { name: string; inputHex: string; nodeRef: NodeRef; expected: Record<string, unknown> }[];
  invalidCases: { name: string; inputHex: string; nodeRef: NodeRef }[];
};

const bytes = (hex: string): Uint8Array =>
  Uint8Array.from(hex.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

describe("normalized capsule codec", () => {
  it("decodes every valid capsule and derives its node identity", async () => {
    for (const testCase of corpus.cases) {
      expect(
        await decodeCapsule(bytes(testCase.inputHex), testCase.nodeRef),
        testCase.name,
      ).toEqual(testCase.expected);
    }
  });

  it("refuses every invalid capsule", async () => {
    expect(corpus.invalidCases.length).toBeGreaterThan(0);
    for (const testCase of corpus.invalidCases) {
      const actual = await decodeCapsule(bytes(testCase.inputHex), testCase.nodeRef);
      expect(actual.status, testCase.name).toBe("rejected");
    }
  });
});
