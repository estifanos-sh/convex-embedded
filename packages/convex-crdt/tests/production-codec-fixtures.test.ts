import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { parseManifest } from "../src/conformance.js";
import {
  parseProductionCodecCorpus,
  readAddressFixture,
  readPreludeFixture,
} from "./support/production-codec-fixture.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as unknown;
const manifest = parseManifest(readJson("manifest.json"));

function validPreludeCorpus() {
  return {
    format: "convex-crdt-production-prelude-vectors/v1",
    preludeBytes: 75,
    cases: [
      {
        name: "mutation base",
        preludeHex: [
          `43475250010000004b${"00".repeat(15)}01${"00".repeat(16)}`,
          "11".repeat(32),
          "0001",
        ].join(""),
        enclosingFrameBytes: 75,
        expected: {
          status: "valid",
          declaredBytes: 75,
          groupIdHex: "000000000000000000000000000000010000000000000000",
          epoch: "0",
          authorContextRootHex: "11".repeat(32),
          operationCount: 1,
        },
      },
    ],
  };
}

describe("production codec fixture contract", () => {
  for (const { path } of manifest.productionCodec.filter(({ path }) =>
    ["production-codec/container-address.json", "production-codec/prelude.json"].includes(path),
  )) {
    it(`${path} is strict and its explicit bytes match the reviewed expectation`, () => {
      const corpus = parseProductionCodecCorpus(readJson(path));
      if (corpus.format === "convex-crdt-production-prelude-vectors/v1") {
        for (const vector of corpus.cases) {
          expect(
            readPreludeFixture(vector.preludeHex, vector.enclosingFrameBytes),
            vector.name,
          ).toEqual(vector.expected);
        }
      } else {
        for (const vector of corpus.cases) {
          expect(readAddressFixture(vector.inputHex), vector.name).toEqual(vector.expected);
        }
      }
    });
  }

  it("lists every ratified production byte-contract corpus", () => {
    expect(manifest.productionCodec.map(({ path }) => path)).toEqual([
      "production-codec/bundle.json",
      "production-codec/container-address.json",
      "production-codec/operation.json",
      "production-codec/prelude.json",
      "production-codec/value.json",
      "production-codec/workload.json",
    ]);
  });

  it("rejects numeric fixture values outside the Rust u32 and u16 domains", () => {
    const enclosing = validPreludeCorpus();
    enclosing.cases[0]!.enclosingFrameBytes = 0x1_0000_0000;
    const declared = validPreludeCorpus();
    declared.cases[0]!.expected.declaredBytes = 0x1_0000_0000;
    const operation = validPreludeCorpus();
    operation.cases[0]!.expected.operationCount = 0x1_0000;

    for (const corpus of [enclosing, declared, operation]) {
      expect(() => parseProductionCodecCorpus(corpus)).toThrow(TypeError);
    }
  });

  it("rejects unknown top-level, case, and expected fields", () => {
    const top = Object.assign(validPreludeCorpus(), { extra: true });
    const vector = validPreludeCorpus();
    Object.assign(vector.cases[0]!, { extra: true });
    const expected = validPreludeCorpus();
    Object.assign(expected.cases[0]!.expected, { extra: true });

    for (const corpus of [top, vector, expected]) {
      expect(() => parseProductionCodecCorpus(corpus)).toThrow(TypeError);
    }
  });

  it("rejects odd-width and uppercase fixture hex", () => {
    const odd = validPreludeCorpus();
    odd.cases[0]!.preludeHex = "0";
    const uppercase = validPreludeCorpus();
    uppercase.cases[0]!.preludeHex = "AA";

    for (const corpus of [odd, uppercase]) {
      expect(() => parseProductionCodecCorpus(corpus)).toThrow(TypeError);
    }
  });

  it("rejects a fixture prelude wider than the fixed 75-byte prefix", () => {
    const corpus = validPreludeCorpus();
    corpus.cases[0]!.preludeHex = "00".repeat(76);

    expect(() => parseProductionCodecCorpus(corpus)).toThrow(TypeError);
  });

  it("never silently ignores a suffix passed directly to the test reader", () => {
    const corpus = validPreludeCorpus();

    expect(readPreludeFixture(`${corpus.cases[0]!.preludeHex}00`, 76)).toEqual({
      status: "rejected",
      code: "trailingBytes",
    });
  });
});
