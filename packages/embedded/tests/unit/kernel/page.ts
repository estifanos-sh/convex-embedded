import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { buildFamilyState, type FamilyFact } from "../../../src/kernel/page.js";
import { concat } from "../../../src/kernel/identity.js";
import type { NodeFamily } from "../../../src/kernel/node.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as {
  pageCodec: {
    lineage: { kind: string; table: string; hostedRowId: string; field: string };
    family: NodeFamily;
    targetBytes: number;
    maximumBytes: number;
    records: FamilyFact[];
    expected: Record<string, unknown>;
  };
};

const encoder = new TextEncoder();
const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);

const lineageKey = async (lineage: (typeof corpus.pageCodec)["lineage"]): Promise<Uint8Array> => {
  const parts = [lineage.table, lineage.hostedRowId, lineage.field].map((p) => encoder.encode(p));
  const body = concat(...parts.flatMap((part) => [u32(part.length), part]));
  const bytes = concat(
    encoder.encode("convex-crdt/field-lineage-key/v1\0"),
    Uint8Array.of(0),
    u32(body.length),
    body,
  );
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return new Uint8Array(await crypto.subtle.digest("SHA-256", copy as ArrayBuffer));
};

describe("normalized state pages", () => {
  it("builds a family's history, projection, trees, and roots", async () => {
    const config = corpus.pageCodec;
    const actual = await buildFamilyState(
      {
        scope: await lineageKey(config.lineage),
        family: config.family,
        targetBytes: config.targetBytes,
        maximumBytes: config.maximumBytes,
      },
      config.records,
    );
    // Compared field by field against the corpus's own expectation, so a drift in any one of the
    // pages, trees, or roots is named rather than reported as one opaque mismatch.
    for (const key of [
      "history",
      "projection",
      "directoryNodes",
      "historyTreeRoot",
      "projectionTreeRoot",
      "stateRoot",
      "stateBytesHex",
      "directoryRoot",
      "directoryBytesHex",
    ] as const) {
      expect(actual[key], key).toEqual(config.expected[key]);
    }
  });
});
