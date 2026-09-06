import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  groupToken,
  identityToken,
  readIdentityToken,
  scalarToken,
  TokenError,
  type IdentityKind,
} from "../../src/kernel/token.js";
import { hex } from "../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../protocol/crdt/v1/binding/behavior.json", import.meta.url),
    "utf8",
  ),
) as {
  identityToken: {
    fieldLineageKeyHex: string;
    otherLineageKeyHex: string;
    sourceEpoch: string;
    restoredEpoch: string;
    rawIdentityHex: string;
    unknownIdentityHex: string;
    vectors: { kind: IdentityKind; tag: number; bytesHex: string; key: string }[];
    restoredOperationBytesHex: string;
    restoredOperationKey: string;
    scalarOffset: number;
    scalarBytesHex: string;
    scalarKey: string;
    expected: Record<string, string>;
  };
  groupToken: Record<string, unknown>;
};

const bytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../g) ?? [], (pair) => Number.parseInt(pair, 16));

describe("binding identity tokens", () => {
  const vector = corpus.identityToken;
  const lineageKey = bytes(vector.fieldLineageKeyHex);
  const epoch = BigInt(vector.sourceEpoch);
  const operationId = bytes(vector.rawIdentityHex);

  it("seals every identity kind with its scope and tag", () => {
    expect(vector.vectors.length).toBeGreaterThan(0);
    for (const expected of vector.vectors) {
      const actual = identityToken(lineageKey, epoch, expected.kind, operationId);
      expect(hex(new Uint8Array(actual.bytes)), expected.kind).toBe(expected.bytesHex);
      expect(actual.key, expected.kind).toBe(expected.key);
    }
  });

  it("rewraps the same raw identity under a restored epoch", () => {
    const restored = identityToken(
      lineageKey,
      BigInt(vector.restoredEpoch),
      "operation",
      operationId,
    );
    expect(hex(new Uint8Array(restored.bytes))).toBe(vector.restoredOperationBytesHex);
    expect(restored.key).toBe(vector.restoredOperationKey);
  });

  it("carries a text scalar's offset beside its operation", () => {
    const scalar = scalarToken(
      lineageKey,
      BigInt(vector.restoredEpoch),
      operationId,
      vector.scalarOffset,
    );
    expect(hex(new Uint8Array(scalar.bytes))).toBe(vector.scalarBytesHex);
    expect(scalar.key).toBe(vector.scalarKey);
  });

  it("refuses a token from another field, kind, or generation", () => {
    const scope = { lineageKey, epoch };
    const good = identityToken(lineageKey, epoch, "operation", operationId);
    expect(hex(readIdentityToken(good.bytes, scope, "operation"))).toBe(vector.rawIdentityHex);

    const foreign = identityToken(bytes(vector.otherLineageKeyHex), epoch, "operation", operationId);
    expect(() => readIdentityToken(foreign.bytes, scope, "operation")).toThrow(
      new TokenError(vector.expected.crossScope as never),
    );

    const wrongKind = identityToken(lineageKey, epoch, "element", operationId);
    expect(() => readIdentityToken(wrongKind.bytes, scope, "operation")).toThrow(
      new TokenError(vector.expected.wrongKind as never),
    );

    const stale = identityToken(lineageKey, BigInt(vector.restoredEpoch), "operation", operationId);
    expect(() => readIdentityToken(stale.bytes, scope, "operation")).toThrow(
      new TokenError(vector.expected.staleAfterRestore as never),
    );
  });

  it("copies its bytes, so mutating the source cannot rewrite a minted identity", () => {
    const mutable = bytes(vector.rawIdentityHex);
    const minted = identityToken(lineageKey, epoch, "operation", mutable);
    const before = hex(new Uint8Array(minted.bytes));
    mutable.fill(0xff);
    expect(hex(new Uint8Array(minted.bytes))).toBe(before);
    // And the token's own buffer is not a window onto the caller's: reading it back still resolves.
    expect(hex(readIdentityToken(minted.bytes, { lineageKey, epoch }, "operation"))).toBe(
      vector.rawIdentityHex,
    );
  });

  it("survives a structured clone, since a token is a value an application may hold", () => {
    const original = identityToken(lineageKey, epoch, "container", operationId);
    const cloned = structuredClone(original);
    expect(cloned.key).toBe(original.key);
    expect(hex(new Uint8Array(cloned.bytes))).toBe(hex(new Uint8Array(original.bytes)));
    expect(readIdentityToken(cloned.bytes, { lineageKey, epoch }, "container")).toBeDefined();
  });
});
