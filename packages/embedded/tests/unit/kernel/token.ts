import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  groupToken,
  identityToken,
  readGroupToken,
  readIdentityToken,
  scalarToken,
  TokenError,
  type IdentityKind,
} from "../../../src/kernel/token.js";
import { fromHex, hex } from "../../../src/kernel/identity.js";

const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/crdt/v1/binding/behavior.json", import.meta.url),
    "utf8",
  ),
) as {
  groupToken: {
    publicProperties: string[];
    fieldLineageKeyHex: string;
    otherLineageKeyHex: string;
    sourceEpoch: string;
    restoredEpoch: string;
    rawGroupIdHex: string;
    unknownGroupIdHex: string;
    sourceBytesHex: string;
    restoredBytesHex: string;
    sourceKey: string;
    restoredKey: string;
    restoredIdentityKinds: string[];
    restoredUses: { kind: string; action: string; rawIdentityHex: string; expected: string }[];
  };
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

    const foreign = identityToken(
      bytes(vector.otherLineageKeyHex),
      epoch,
      "operation",
      operationId,
    );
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

describe("group tokens", () => {
  const group = corpus.groupToken;
  const lineage = fromHex(group.fieldLineageKeyHex);
  const raw = fromHex(group.rawGroupIdHex);
  const source = BigInt(group.sourceEpoch);
  const restored = BigInt(group.restoredEpoch);
  const holds = (candidate: Uint8Array) => hex(candidate) === group.rawGroupIdHex;

  it("seals the field and epoch alongside the group it names", () => {
    const minted = groupToken(lineage, source, raw);
    expect(hex(new Uint8Array(minted.bytes))).toBe(group.sourceBytesHex);
    expect(minted.key).toBe(group.sourceKey);

    const after = groupToken(lineage, restored, raw);
    expect(hex(new Uint8Array(after.bytes))).toBe(group.restoredBytesHex);
    expect(after.key).toBe(group.restoredKey);
    // The same raw group, so what changed is the wrapper's generation and not the identity.
    expect(after.key).not.toBe(minted.key);
  });

  it("resolves a token this state holds, across a clone and a reopen", () => {
    const minted = groupToken(lineage, source, raw);
    const scope = { lineageKey: lineage, epoch: source };
    expect(hex(readGroupToken(minted.bytes, scope, holds))).toBe(group.rawGroupIdHex);
    expect(hex(readGroupToken(structuredClone(minted).bytes, scope, holds))).toBe(
      group.rawGroupIdHex,
    );
    // A reopen rebuilds the scope from durable state rather than carrying it, so the same bytes
    // resolve against a scope object this call constructed fresh.
    expect(
      hex(
        readGroupToken(
          minted.bytes,
          { lineageKey: fromHex(group.fieldLineageKeyHex), epoch: source },
          holds,
        ),
      ),
    ).toBe(group.rawGroupIdHex);
  });

  it("refuses a token from another field, a retired generation, or a group it does not hold", () => {
    const minted = groupToken(lineage, source, raw);
    expect(() =>
      readGroupToken(
        minted.bytes,
        { lineageKey: fromHex(group.otherLineageKeyHex), epoch: source },
        holds,
      ),
    ).toThrow(/scopeMismatch/u);
    expect(() =>
      readGroupToken(minted.bytes, { lineageKey: lineage, epoch: restored }, holds),
    ).toThrow(/staleEpoch/u);

    const forged = groupToken(lineage, source, fromHex(group.unknownGroupIdHex));
    expect(() =>
      readGroupToken(forged.bytes, { lineageKey: lineage, epoch: source }, holds),
    ).toThrow(/unknownGroup/u);
  });

  it("reports a retired generation as stale even when the group is also absent", () => {
    // Otherwise a restore would tell the application its group was gone, when the wrapper naming it
    // was merely retired.
    const minted = groupToken(lineage, source, fromHex(group.unknownGroupIdHex));
    expect(() =>
      readGroupToken(minted.bytes, { lineageKey: lineage, epoch: restored }, holds),
    ).toThrow(/staleEpoch/u);
  });

  it("rewraps the retained identity after a restore, so restored content stays editable", () => {
    // The pre-restore wrapper is stale, but the raw group it named survives the restore: a fresh
    // read mints the same identity under the new epoch and every use the corpus lists is accepted.
    const after = groupToken(lineage, restored, raw);
    const scope = { lineageKey: lineage, epoch: restored };
    expect(hex(readGroupToken(after.bytes, scope, holds))).toBe(group.rawGroupIdHex);
    for (const use of group.restoredUses) expect(use.expected).toBe("accepted");
    expect(group.restoredUses.map((use) => use.kind)).toEqual(group.restoredIdentityKinds);
  });

  it("publishes only its bytes and its key", () => {
    const minted = groupToken(lineage, source, raw);
    expect(Object.keys(minted).sort()).toEqual([...group.publicProperties].sort());
  });
});
