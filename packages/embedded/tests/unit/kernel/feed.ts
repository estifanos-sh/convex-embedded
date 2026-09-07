import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  causalScope,
  entryBytes,
  entryDigest,
  genesisPrefixDigest,
  prefixStep,
  type FeedMember,
} from "../../../src/kernel/feed.js";
import { concat, hex } from "../../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as {
  vectors: {
    genesis: { lineage: Lineage; epoch: string; prefixDigest: string };
    feedEntries: {
      name: string;
      lineage: Lineage;
      epoch: string;
      committedAt: string;
      outerOwnerHex: string;
      members: FeedMember[];
      expected: { scopeHex: string; entryHex: string; entryDigest: string; d0: string; d1: string };
    }[];
  };
};

type Lineage = { kind: string; table: string; hostedRowId: string; field: string };

const encoder = new TextEncoder();
const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);

const lineageKey = async (lineage: Lineage): Promise<Uint8Array> => {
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

const fromHex = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

describe("feed prefix chain", () => {
  it("starts an epoch at its genesis digest", async () => {
    const { genesis } = corpus.vectors;
    const scope = causalScope(await lineageKey(genesis.lineage), BigInt(genesis.epoch));
    expect(await genesisPrefixDigest(scope)).toBe(genesis.prefixDigest);
  });

  it("derives every entry's bytes, digest, and the prefix it advances to", async () => {
    expect(corpus.vectors.feedEntries.length).toBeGreaterThan(0);
    for (const vector of corpus.vectors.feedEntries) {
      const scope = causalScope(await lineageKey(vector.lineage), BigInt(vector.epoch));
      expect(hex(scope), vector.name).toBe(vector.expected.scopeHex);

      const owner = fromHex(vector.outerOwnerHex);
      const committedAt = BigInt(vector.committedAt);
      expect(hex(entryBytes(scope, committedAt, owner, vector.members)), vector.name).toBe(
        vector.expected.entryHex,
      );

      const digest = await entryDigest(scope, committedAt, owner, vector.members);
      expect(digest, vector.name).toBe(vector.expected.entryDigest);
      expect(await genesisPrefixDigest(scope), vector.name).toBe(vector.expected.d0);
      expect(await prefixStep(vector.expected.d0, digest), vector.name).toBe(vector.expected.d1);
    }
  });
});
