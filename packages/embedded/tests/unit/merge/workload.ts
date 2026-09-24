import { decodeValue } from "../../testkit/merge/codec.js";
import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { decodeAuthored } from "../../../src/merge/operation.js";
import { ByteReader } from "../../../src/merge/bytes.js";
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
          decodeAuthored(new ByteReader(bytes));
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
});
