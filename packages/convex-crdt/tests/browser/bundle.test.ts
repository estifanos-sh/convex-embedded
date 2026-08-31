import { decodeBundle, parseBundleCorpus } from "@convex-crdt-test/bundle";
import { describe, expect, it } from "vitest";

import bundleJson from "../../../../protocol/crdt/v1/production-codec/bundle.json";

const corpus = parseBundleCorpus(bundleJson);

describe("CBND/v1 browser portability", () => {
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
});
