import { describe, expect, it } from "vitest";

import vectorJson from "../../../../protocol/crdt/v1/identity/vectors.json";
import {
  classifyRetry,
  decodeActor,
  decodeGroupId,
  deriveIdentityKey,
  deriveOuterOwner,
  deriveProvisionalFieldLineage,
  encodeGroupId,
  encodeOperationId,
  encodeScalarId,
  fingerprint,
  fromHex,
  hex,
  IdentityError,
  mintActor,
  operationText,
  parseOperationText,
  reserveGroupCounter,
  type IdentityKeyV1,
} from "@convex-crdt-test/identity";

const vectors = vectorJson;

function fixtureText(value: string | { repeat: string; count: number; suffix?: string }): string {
  return typeof value === "string"
    ? value
    : `${value.repeat.repeat(value.count)}${value.suffix ?? ""}`;
}

async function identityKeyForRaw(rawHex: string): Promise<IdentityKeyV1> {
  const vector = vectors.identityKeys.find((candidate) => candidate.rawHex === rawHex);
  if (vector === undefined) throw new Error(`unknown identity key digest ${rawHex}`);
  return deriveIdentityKey(fixtureText(vector.tokenIdentifier));
}

describe("production identity v1 browser portability", () => {
  it("matches every fixed-width and exact-u64 vector", () => {
    for (const vector of vectors.valid) {
      const identity = {
        actorId: decodeActor(fromHex(vector.actorHex)),
        counter: BigInt(vector.counter),
        ordinal: vector.ordinal,
        scalarOffset: vector.scalarOffset,
      };
      expect(hex(encodeGroupId(identity))).toBe(vector.groupHex);
      expect(hex(encodeOperationId(identity))).toBe(vector.opHex);
      expect(hex(encodeScalarId(identity))).toBe(vector.scalarHex);
      expect(decodeGroupId(fromHex(vector.groupHex)).counter.toString()).toBe(vector.counter);
      expect(operationText(identity)).toBe(vector.opText);
      expect(parseOperationText(vector.opText)).toEqual({
        actorId: identity.actorId,
        counter: identity.counter,
        ordinal: identity.ordinal,
      });
    }
  });

  it("matches every fingerprint without a Node Buffer shim", async () => {
    expect("Buffer" in globalThis).toBe(false);
    for (const vector of vectors.fingerprints) {
      const actual = await fingerprint(fromHex(vector.canonicalHex));
      expect(actual.length).toBe(vector.length);
      expect(hex(actual.digest)).toBe(vector.digestHex);
    }
  });

  it("derives every outer owner and provisional lineage with browser WebCrypto", async () => {
    for (const vector of vectors.identityKeys) {
      const actual = await deriveIdentityKey(fixtureText(vector.tokenIdentifier));
      expect(actual.slice(4)).toBe(vector.rawHex);
      expect(actual).toBe(vector.expected);
    }
    for (const vector of vectors.outerOwners) {
      await expect(
        deriveOuterOwner({
          identityKey: await identityKeyForRaw(vector.identityKeyHex),
          replayId: fixtureText(vector.replayId),
        }),
      ).resolves.toBe(vector.expected);
    }
    for (const vector of vectors.provisionalLineages) {
      await expect(
        deriveProvisionalFieldLineage({
          identityKey: await identityKeyForRaw(vector.identityKeyHex),
          mutationId: fixtureText(vector.mutationId),
          insertOrdinal: vector.insertOrdinal,
          table: fixtureText(vector.table),
          field: fixtureText(vector.field),
        }),
      ).resolves.toBe(vector.expected);
    }
  });

  it("classifies lookup-scoped settlement metadata before epoch", async () => {
    const canonicalBytes = fromHex("00");
    const identityKey = await deriveIdentityKey(
      fixtureText(vectors.identityKeys[0]!.tokenIdentifier),
    );
    const outerOwner = await deriveOuterOwner({ identityKey, replayId: "replay:alpha" });
    await expect(
      classifyRetry({
        settled: {
          fingerprint: await fingerprint(canonicalBytes),
          outerOwner,
        },
        canonicalBytes,
        outerOwner,
        authoredEpoch: 1n,
        activeEpoch: 2n,
      }),
    ).resolves.toBe("duplicate");
  });

  it("uses only the injected 16-byte entropy source", () => {
    const previous = Math.random;
    Math.random = () => {
      throw new Error("Math.random must not be used");
    };
    try {
      const actorId = mintActor((groupId) =>
        groupId.set(fromHex("00112233445566778899aabbccddeeff")),
      );
      expect(actorId.length).toBe(16);
    } finally {
      Math.random = previous;
    }
  });

  it("fails closed after 16 forbidden zero entropy draws", () => {
    let calls = 0;
    try {
      mintActor(() => {
        calls += 1;
      });
      throw new Error("zero entropy must fail");
    } catch (error) {
      expect(error).toBeInstanceOf(IdentityError);
      expect((error as IdentityError).code).toBe("entropyUnavailable");
    }
    expect(calls).toBe(16);
  });

  it("classifies a different hosted outer owner as an identity conflict", async () => {
    const canonicalBytes = fromHex("00");
    const identityKey = await deriveIdentityKey(
      fixtureText(vectors.identityKeys[0]!.tokenIdentifier),
    );
    const outerOwner = await deriveOuterOwner({ identityKey, replayId: "replay:alpha" });
    const differentOuterOwner = await deriveOuterOwner({
      identityKey,
      replayId: "replay:beta",
    });
    await expect(
      classifyRetry({
        settled: {
          fingerprint: await fingerprint(canonicalBytes),
          outerOwner,
        },
        canonicalBytes,
        outerOwner: differentOuterOwner,
        authoredEpoch: 1n,
        activeEpoch: 1n,
      }),
    ).resolves.toBe("identityConflict");
  });

  it("exhausts an actor after reserving its maximum counter", () => {
    expect(reserveGroupCounter(0xffff_ffff_ffff_ffffn)).toEqual({
      counter: 0xffff_ffff_ffff_ffffn,
      nextCounter: null,
    });
    try {
      reserveGroupCounter(null);
      throw new Error("exhausted actor must fail");
    } catch (error) {
      expect(error).toBeInstanceOf(IdentityError);
      expect((error as IdentityError).code).toBe("counterExhausted");
    }
  });
});
