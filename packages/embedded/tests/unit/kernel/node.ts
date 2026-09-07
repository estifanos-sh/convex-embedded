import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { encodeNodeRef, nodeMatches, nodeRef, type NodeFamily } from "../../../src/kernel/node.js";
import { hex } from "../../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as {
  vectors: {
    nodeContent: {
      name: string;
      family: NodeFamily;
      codec: number;
      bytesHex: string;
      expected: {
        family: string;
        codec: number;
        canonicalLength: number;
        rootHash: string;
        refHex: string;
      };
    }[];
    nodeRefEncoding: {
      name: string;
      ref: { family: NodeFamily; codec: number; canonicalLength: number; rootHash: string };
      expectedHex: string;
    }[];
  };
};

const bytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

describe("content-addressed node identity", () => {
  it("derives a reference from a run of canonical bytes", async () => {
    expect(corpus.vectors.nodeContent.length).toBeGreaterThan(0);
    for (const vector of corpus.vectors.nodeContent) {
      const ref = await nodeRef(vector.family, vector.codec, bytes(vector.bytesHex));
      expect(ref, vector.name).toEqual({
        family: vector.expected.family,
        codec: vector.expected.codec,
        canonicalLength: vector.expected.canonicalLength,
        rootHash: vector.expected.rootHash,
      });
      expect(hex(encodeNodeRef(ref)), vector.name).toBe(vector.expected.refHex);
      expect(await nodeMatches(ref, bytes(vector.bytesHex)), vector.name).toBe(true);
    }
  });

  it("encodes every family's reference at its registered tag", () => {
    expect(corpus.vectors.nodeRefEncoding.length).toBeGreaterThan(0);
    for (const vector of corpus.vectors.nodeRefEncoding) {
      expect(hex(encodeNodeRef(vector.ref)), vector.name).toBe(vector.expectedHex);
    }
  });
});
