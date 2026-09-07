import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { buildSettlement, type SettlementFact } from "../../../src/kernel/settlement.js";
import {
  restoreOriginBytes,
  retentionPreimage,
  retentionRoot,
  semanticPreimage,
  semanticRoot,
  type RestoreOrigin,
} from "../../../src/kernel/fold.js";
import { concat, hex } from "../../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/hosted/native-component.json", import.meta.url),
    "utf8",
  ),
) as {
  pageCodec: { targetBytes: number; maximumBytes: number };
  fullFoldBase: {
    canonicalRoots: {
      name: string;
      scope: { lineage: { table: string; hostedRowId: string; field: string }; epoch: string };
      settlementFacts: SettlementFact[];
      throughCommitTs: string | null;
      entryCount: string;
      prefixDigestHex: string;
      contextRootHex: string;
      clockRoot: never;
      maximumHeight: string;
      stateRoot: never;
      pageDirectoryRoot: never;
      orderDirectoryRoot: never;
      rootKind: number;
      restoreOrigin: RestoreOrigin | null;
      generatedSettlementFacts: { count: number; firstActorByte: number };
      expected: Record<string, unknown>;
    }[];
  };
};

const encoder = new TextEncoder();
const u16 = (value: number): Uint8Array => Uint8Array.of((value >>> 8) & 0xff, value & 0xff);
const u32 = (value: number): Uint8Array =>
  Uint8Array.of((value >>> 24) & 0xff, (value >>> 16) & 0xff, (value >>> 8) & 0xff, value & 0xff);
const u64 = (value: bigint): Uint8Array => {
  const out = new Uint8Array(8);
  let rest = value;
  for (let index = 7; index >= 0; index -= 1) {
    out[index] = Number(rest & 0xffn);
    rest >>= 8n;
  }
  return out;
};

const sha = async (bytes: Uint8Array): Promise<string> => {
  const copy = bytes.buffer.slice(bytes.byteOffset, bytes.byteOffset + bytes.byteLength);
  return hex(new Uint8Array(await crypto.subtle.digest("SHA-256", copy as ArrayBuffer)));
};

/**
 * The corpus states most of its facts as a generator rather than as literals: ninety-six of them
 * differ only by one actor byte, and writing each out would bury the one hand-authored fact that
 * carries the interesting shape.
 */
const generated = async (generator: {
  count: number;
  firstActorByte: number;
}): Promise<SettlementFact[]> =>
  Promise.all(
    Array.from({ length: generator.count }, async (_, offset) => {
      const actorByte = generator.firstActorByte + offset;
      const actor = "00".repeat(15) + actorByte.toString(16).padStart(2, "0");
      const index = u16(actorByte);
      const applied = actorByte % 2 === 0;
      return {
        groupIdHex: `${actor}${"00".repeat(7)}01`,
        outerOwnerHex: actorByte.toString(16).padStart(2, "0").repeat(32),
        causalHeight: String(actorByte),
        authorContextRootHex: await sha(
          concat(encoder.encode("convex-crdt/generated-settlement-context/v1\0"), index),
        ),
        canonicalGroupLength: 100 + actorByte,
        groupFingerprintHex: await sha(
          concat(encoder.encode("convex-crdt/generated-settlement-fingerprint/v1\0"), index),
        ),
        disposition: applied ? 0 : 1,
        appliedKind: applied ? ("ordinary" as const) : null,
      };
    }),
  );

const causalScope = async (
  lineage: { table: string; hostedRowId: string; field: string },
  epoch: bigint,
): Promise<Uint8Array> => {
  const parts = [lineage.table, lineage.hostedRowId, lineage.field].map((p) => encoder.encode(p));
  const body = concat(...parts.flatMap((part) => [u32(part.length), part]));
  const key = await sha(
    concat(
      encoder.encode("convex-crdt/field-lineage-key/v1\0"),
      Uint8Array.of(0),
      u32(body.length),
      body,
    ),
  );
  return concat(Uint8Array.from(key.match(/../g)!.map((p) => parseInt(p, 16))), u64(epoch));
};

describe("settlement pages", () => {
  for (const vector of corpus.fullFoldBase.canonicalRoots) {
    it(vector.name, async () => {
      const scope = await causalScope(vector.scope.lineage, BigInt(vector.scope.epoch));
      const facts = [
        ...vector.settlementFacts,
        ...(await generated(vector.generatedSettlementFacts)),
      ];
      const actual = await buildSettlement(
        scope,
        corpus.pageCodec.targetBytes,
        corpus.pageCodec.maximumBytes,
        facts,
      );
      const expected = vector.expected as {
        settlementPages: {
          prefixBits: number;
          prefixHex: string;
          recordCount: number;
          nodeRef: unknown;
        }[];
        settlementTreeNodes: {
          kind: string;
          prefixBits: number;
          prefixHex: string;
          recordCount: number;
          nodeRef: unknown;
        }[];
        settlementTreeRoot: unknown;
        settlementRootBytesHex: string;
        settlementRoot: unknown;
      };
      expect(
        actual.pages.map(({ prefixBits, prefixHex, recordCount, nodeRef }) => ({
          prefixBits,
          prefixHex,
          recordCount,
          nodeRef,
        })),
      ).toEqual(expected.settlementPages);
      expect(
        actual.treeNodes.map(({ kind, prefixBits, prefixHex, recordCount, nodeRef }) => ({
          kind,
          prefixBits,
          prefixHex,
          recordCount,
          nodeRef,
        })),
      ).toEqual(expected.settlementTreeNodes);
      expect(actual.treeRoot).toEqual(expected.settlementTreeRoot);
      expect(actual.rootBytesHex).toBe(expected.settlementRootBytesHex);
      expect(actual.root).toEqual(expected.settlementRoot);

      const full = vector as unknown as {
        throughCommitTs: string | null;
        entryCount: string;
        prefixDigestHex: string;
        contextRootHex: string;
        clockRoot: never;
        maximumHeight: string;
        stateRoot: never;
        pageDirectoryRoot: never;
        orderDirectoryRoot: never;
        rootKind: number;
        restoreOrigin: RestoreOrigin | null;
      };
      const more = vector.expected as unknown as {
        rootKindHex: string;
        restoreOriginBytesHex: string;
        retentionPreimageHex: string;
        retentionRootHex: string;
        semanticPreimageHex: string;
        semanticRootHex: string;
      };
      expect(hex(Uint8Array.of(full.rootKind))).toBe(more.rootKindHex);
      if (full.restoreOrigin !== null) {
        expect(hex(restoreOriginBytes(full.restoreOrigin))).toBe(more.restoreOriginBytesHex);
      }
      expect(hex(retentionPreimage(scope, full.rootKind, full.restoreOrigin))).toBe(
        more.retentionPreimageHex,
      );
      const retention = await retentionRoot(scope, full.rootKind, full.restoreOrigin);
      expect(retention).toBe(more.retentionRootHex);

      const base = {
        throughCommitTs: full.throughCommitTs,
        entryCount: full.entryCount,
        prefixDigestHex: full.prefixDigestHex,
        contextRootHex: full.contextRootHex,
        clockRoot: full.clockRoot,
        maximumHeight: full.maximumHeight,
        stateRoot: full.stateRoot,
        pageDirectoryRoot: full.pageDirectoryRoot,
        orderDirectoryRoot: full.orderDirectoryRoot,
        settlementRoot: actual.root,
      };
      expect(hex(semanticPreimage(scope, base, retention))).toBe(more.semanticPreimageHex);
      expect(await semanticRoot(scope, base, retention)).toBe(more.semanticRootHex);
    });
  }
});
