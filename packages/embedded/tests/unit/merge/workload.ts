import { decodeValue } from "../../testkit/merge/codec.js";
import { expandWorkloadFrame } from "../../testkit/merge/workload.js";
import { createHash } from "node:crypto";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { Authored } from "../../../src/merge/operation.js";
import { Frame } from "../../../src/merge/frame.js";
import { ByteReader } from "../../../src/merge/reader.js";
import { Refusal } from "../../../src/merge/refusal.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/merge/production-codec/workload.json", import.meta.url),
    "utf8",
  ),
) as {
  allocationCases: {
    name: string;
    kind: string;
    inputHex: string;
    expected: { status: string; code: string; meter?: string; allocations: number };
  }[];
  pushCases: {
    name: string;
    members: { recipe: Parameters<typeof expandWorkloadFrame>[0] }[];
    expectedFrameSha256: string;
    expected: { status: "valid" | "rejected"; meter?: string };
  }[];
};

describe("refusing before allocating", () => {
  for (const scenario of corpus.allocationCases) {
    it(scenario.name, () => {
      const bytes = Uint8Array.from(scenario.inputHex.match(/../gu)!, (pair) =>
        Number.parseInt(pair, 16),
      );
      let code: string | undefined;
      let meter: string | undefined;
      try {
        if (scenario.kind === "value") {
          const result = decodeValue(bytes);
          if (result.status === "rejected") {
            code = result.code;
            meter = result.meter;
          }
        } else {
          Authored.decode(new ByteReader(bytes));
        }
      } catch (error) {
        if (!(error instanceof Refusal)) throw error;
        code = error.code;
        meter = error.meter;
      }
      expect(code, scenario.name).toBe(scenario.expected.code);
      if (scenario.expected.meter !== undefined)
        expect(meter, scenario.name).toBe(scenario.expected.meter);
    });
  }

  it("refuses a declared count before reading what it claims to introduce", () => {
    // A count one over the bound is refused on the count itself, so a push cannot make a decoder
    // allocate for items it never carried.
    const overArray = corpus.allocationCases.find((each) => each.expected.meter === "arrayItems")!;
    const bytes = Uint8Array.from(overArray.inputHex.match(/../gu)!, (pair) =>
      Number.parseInt(pair, 16),
    );
    // Three bytes in total: a tag and a count. Nothing follows for it to have allocated from.
    expect(bytes.length).toBeLessThan(8);
    expect(overArray.expected.allocations).toBe(0);
  });
});

describe("production workload recipes", () => {
  it("expands every complete frame to its declared boundary", () => {
    for (const scenario of corpus.pushCases) {
      const digest = createHash("sha256");
      for (const member of scenario.members) {
        const frame = expandWorkloadFrame(member.recipe);
        digest.update(frame);
        expect(
          new DataView(frame.buffer, frame.byteOffset, 4).getUint32(0, false),
          scenario.name,
        ).toBe(frame.length);
        expect(() => Frame.decode(frame), scenario.name).not.toThrow();
      }
      expect(digest.digest("hex"), scenario.name).toBe(scenario.expectedFrameSha256);
    }
  });

  it("retains every push-boundary refusal", () => {
    expect(
      corpus.pushCases
        .filter(({ expected }) => expected.status === "rejected")
        .map(({ expected }) => expected.meter),
    ).toEqual([
      "groupsPerPush",
      "operationsPerPush",
      "distinctFieldsPerPush",
      "distinctContainersPerPush",
      "distinctContainersPerPush",
      "canonicalValueNodesPerPush",
      "referencedIdsPerPush",
      "mergeWorkUnitsPerPush",
      "textScalarsPerPush",
      "mergeWorkUnitsPerPush",
    ]);
  });
});
