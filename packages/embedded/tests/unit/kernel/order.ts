import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  encodeOrderMeasure,
  orderIndexKey,
  orderItemFrame,
  orderLeafBytes,
  orderPageId,
  orderPageRef,
  type OrderKind,
  type OrderMeasure,
} from "../../../src/kernel/order.js";
import { hex } from "../../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as {
  orderTopology: {
    vectors: {
      name: string;
      stateScopeHex: string;
      kind: OrderKind;
      containerIdHex: string;
      parentIdHex: string | null;
      leftPageIdHex: string;
      transitionDigestHex: string;
      splitOrdinal: number;
      measure: Record<keyof OrderMeasure, string>;
      expected: { indexKeyHex: string; pageIdHex: string; measureHex: string };
    }[];
    codec: {
      stateScopeHex: string;
      indexKeyHex: string;
      leafPageIdHex: string;
      branchPageIdHex: string;
      operationIdHex: string;
      parentPageIdHex: string;
      positionIdHex: string;
      scalarIdHex: string;
      text: string;
      expected: Record<string, string>;
    };
  };
};

const bytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

describe("order page codec", () => {
  const codec = corpus.orderTopology.codec;
  const scope = bytes(codec.stateScopeHex);
  const indexKey = bytes(codec.indexKeyHex);
  const leafPageId = bytes(codec.leafPageIdHex);
  const positionId = bytes(codec.positionIdHex);
  const operationId = bytes(codec.operationIdHex);
  const scalarId = bytes(codec.scalarIdHex);

  it("frames every item kind", () => {
    expect(hex(orderItemFrame({ tag: 0, positionId, visible: true })), "sequence open").toBe(
      codec.expected.sequenceOpenFrameHex,
    );
    expect(hex(orderItemFrame({ tag: 1, positionId })), "sequence close").toBe(
      codec.expected.sequenceCloseFrameHex,
    );
    expect(
      hex(
        orderItemFrame({
          tag: 2,
          scalarId,
          scalarCount: [...codec.text].length,
          visible: true,
          text: codec.text,
        }),
      ),
      "text slice",
    ).toBe(codec.expected.textSliceFrameHex);
    expect(hex(orderItemFrame({ tag: 3, operationId })), "text close").toBe(
      codec.expected.textCloseFrameHex,
    );
    expect(hex(orderItemFrame({ tag: 4, positionId, visible: true })), "tree open").toBe(
      codec.expected.treeOpenFrameHex,
    );
    expect(hex(orderItemFrame({ tag: 5, positionId })), "tree close").toBe(
      codec.expected.treeCloseFrameHex,
    );
  });

  it("encodes a leaf page and its reference, per ordered kind", async () => {
    // Each leaf holds an open and its close: a placement's span is bounded on both sides, which is
    // what lets a branch sum a subtree's measure without visiting the items inside it.
    const cases = [
      {
        kind: "sequence" as const,
        items: [
          { tag: 0 as const, positionId, visible: true },
          { tag: 1 as const, positionId },
        ],
        page: "sequenceLeafPageHex",
        ref: "sequenceLeafRef",
        pageId: leafPageId,
      },
      {
        kind: "text" as const,
        items: [
          {
            tag: 2 as const,
            scalarId,
            scalarCount: [...codec.text].length,
            visible: true,
            text: codec.text,
          },
          { tag: 3 as const, operationId },
        ],
        page: "textLeafPageHex",
        ref: "textLeafRef",
        pageId: bytes(codec.parentPageIdHex),
      },
      {
        kind: "treeChildren" as const,
        items: [
          { tag: 4 as const, positionId, visible: true },
          { tag: 5 as const, positionId },
        ],
        page: "treeLeafPageHex",
        ref: "treeLeafRef",
        // The tree leaf's id is derived rather than one of the vector's fixed constants, and the
        // codec vector does not restate the transition it came from. The derivation itself is
        // covered by the topology vectors below.
        pageId: bytes(codec.expected.treeLeafPageHex).slice(90, 122),
      },
    ];
    for (const testCase of cases) {
      const encoded = orderLeafBytes(scope, indexKey, testCase.pageId, testCase.items);
      expect(hex(encoded), testCase.kind).toBe(codec.expected[testCase.page]);
      // The corpus records an order page's reference as its length and digest; the family and
      // codec are fixed by the page kind, so it states only what varies.
      const ref = await orderPageRef(testCase.kind, encoded);
      expect({ length: ref.canonicalLength, hash: ref.rootHash }, testCase.kind).toEqual(
        (codec.expected as unknown as Record<string, unknown>)[testCase.ref],
      );
    }
  });
});

describe("order index and page identity", () => {
  it("derives every vector's index key, page id, and measure", async () => {
    const vectors = corpus.orderTopology.vectors;
    expect(vectors.length).toBeGreaterThan(0);
    for (const vector of vectors) {
      const scope = bytes(vector.stateScopeHex);
      const indexKey = await orderIndexKey(
        scope,
        vector.kind,
        bytes(vector.containerIdHex),
        vector.parentIdHex === null ? null : bytes(vector.parentIdHex),
      );
      expect(hex(indexKey), vector.name).toBe(vector.expected.indexKeyHex);
      expect(
        hex(
          await orderPageId(
            scope,
            indexKey,
            bytes(vector.leftPageIdHex),
            bytes(vector.transitionDigestHex),
            vector.splitOrdinal,
          ),
        ),
        vector.name,
      ).toBe(vector.expected.pageIdHex);
      expect(
        hex(
          encodeOrderMeasure({
            historicalAnchors: BigInt(vector.measure.historicalAnchors),
            visibleItems: BigInt(vector.measure.visibleItems),
            unicodeScalars: BigInt(vector.measure.unicodeScalars),
            utf8Bytes: BigInt(vector.measure.utf8Bytes),
            utf16Units: BigInt(vector.measure.utf16Units),
          }),
        ),
        vector.name,
      ).toBe(vector.expected.measureHex);
    }
  });
});
