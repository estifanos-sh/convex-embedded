import { describe, expect, expectTypeOf, it } from "vitest";

import vectorJson from "../../../protocol/crdt/v1/identity/vectors.json";
import type { GroupId as PublicGroupId, OperationId as PublicOperationId } from "../src/index.js";
import {
  actorText,
  classifyRetry,
  compareBytes,
  decodeActor,
  decodeGroupId,
  decodeOperationId,
  decodeScalarId,
  deriveIdentityKey,
  deriveOuterOwner,
  deriveProvisionalFieldLineage,
  encodeActor,
  encodeGroupId,
  encodeOperationId,
  encodeScalarId,
  equalFingerprint,
  fingerprint,
  fromHex,
  groupText,
  hex,
  IdentityError,
  mintActor,
  operationText,
  parseActorText,
  parseGroupText,
  parseOperationText,
  reserveGroupCounter,
  type IdentityKeyV1,
  type SettledIdentity,
} from "../src/identity.js";

type Valid = {
  name: string;
  actorHex: string;
  counter: string;
  ordinal: number;
  scalarOffset: number;
  groupHex: string;
  opHex: string;
  scalarHex: string;
  actorText: string;
  groupText: string;
  opText: string;
};
type TextFixture = string | { repeat: string; count: number; suffix?: string };
type IdentityKeyVector = {
  name: string;
  tokenIdentifier: TextFixture;
  tokenIdentifierUtf8Length: number;
  rawHex: string;
  expected: string;
};
type OuterOwnerVector = {
  name: string;
  identityKeyHex: string;
  replayId: TextFixture;
  replayIdUtf8Length: number;
  irrelevant: Record<string, string>;
  expected: string;
};
type ProvisionalLineageVector = {
  name: string;
  identityKeyHex: string;
  mutationId: TextFixture;
  insertOrdinal: number;
  table: TextFixture;
  field: TextFixture;
  utf8Lengths: { mutationId: number; table: number; field: number };
  irrelevant: Record<string, string>;
  expected: string;
};
type InvalidDerivation =
  | {
      kind: "identityKey";
      name: string;
      tokenIdentifier: TextFixture;
      code: string;
    }
  | {
      kind: "outerOwner";
      name: string;
      identityKeyHex: string;
      replayId: TextFixture;
      code: string;
    }
  | {
      kind: "provisionalLineage";
      name: string;
      identityKeyHex: string;
      mutationId: TextFixture;
      insertOrdinal: number;
      table: TextFixture;
      field: TextFixture;
      code: string;
    };
const vectors = vectorJson as typeof vectorJson & {
  valid: Valid[];
  identityKeys: IdentityKeyVector[];
  outerOwners: OuterOwnerVector[];
  provisionalLineages: ProvisionalLineageVector[];
  invalidDerivations: InvalidDerivation[];
};

function fixtureText(value: TextFixture): string {
  return typeof value === "string"
    ? value
    : `${value.repeat.repeat(value.count)}${value.suffix ?? ""}`;
}

async function identityKeyForRaw(rawHex: string): Promise<IdentityKeyV1> {
  const vector = vectors.identityKeys.find((candidate) => candidate.rawHex === rawHex);
  if (vector === undefined) throw new Error(`unknown identity key digest ${rawHex}`);
  return deriveIdentityKey(fixtureText(vector.tokenIdentifier));
}

function expectCode(run: () => unknown, code: string): void {
  try {
    run();
    throw new Error(`expected ${code}`);
  } catch (error) {
    expect(error).toBeInstanceOf(IdentityError);
    expect((error as IdentityError).code).toBe(code);
  }
}

async function expectAsyncCode(run: () => Promise<unknown>, code: string): Promise<void> {
  try {
    await run();
    throw new Error(`expected ${code}`);
  } catch (error) {
    expect(error).toBeInstanceOf(IdentityError);
    expect((error as IdentityError).code).toBe(code);
  }
}

describe("production identity v1", () => {
  it("publishes scoped copy-owned tokens rather than diagnostic strings or raw byte views", () => {
    expectTypeOf<PublicGroupId>().toMatchTypeOf<Readonly<{ bytes: ArrayBuffer; key: string }>>();
    expectTypeOf<PublicGroupId>().not.toMatchTypeOf<string>();
    expectTypeOf<PublicGroupId>().not.toMatchTypeOf<Readonly<Uint8Array>>();
    expectTypeOf<PublicGroupId>().not.toMatchTypeOf<PublicOperationId>();
  });

  for (const vector of vectors.valid) {
    it(`round-trips ${vector.name}`, () => {
      const identity = {
        actorId: decodeActor(fromHex(vector.actorHex)),
        counter: BigInt(vector.counter),
        ordinal: vector.ordinal,
        scalarOffset: vector.scalarOffset,
      };
      expect(hex(encodeActor(identity.actorId))).toBe(vector.actorHex);
      expect(hex(encodeGroupId(identity))).toBe(vector.groupHex);
      expect(hex(encodeOperationId(identity))).toBe(vector.opHex);
      expect(hex(encodeScalarId(identity))).toBe(vector.scalarHex);
      expect(decodeActor(fromHex(vector.actorHex))).toEqual(identity.actorId);
      expect(decodeGroupId(fromHex(vector.groupHex))).toEqual({
        actorId: identity.actorId,
        counter: identity.counter,
      });
      expect(decodeOperationId(fromHex(vector.opHex))).toEqual({
        actorId: identity.actorId,
        counter: identity.counter,
        ordinal: identity.ordinal,
      });
      expect(decodeScalarId(fromHex(vector.scalarHex))).toEqual(identity);
      expect(actorText(identity.actorId)).toBe(vector.actorText);
      expect(groupText(identity)).toBe(vector.groupText);
      expect(operationText(identity)).toBe(vector.opText);
      expect(parseActorText(vector.actorText)).toEqual(identity.actorId);
      expect(parseGroupText(vector.groupText)).toEqual({
        actorId: identity.actorId,
        counter: identity.counter,
      });
      expect(parseOperationText(vector.opText)).toEqual({
        actorId: identity.actorId,
        counter: identity.counter,
        ordinal: identity.ordinal,
      });
    });
  }

  it("rejects invalid byte widths and zero actorId", () => {
    for (const vector of vectors.invalidBytes) {
      const bytes = fromHex(vector.inputHex);
      const run = (): unknown => {
        if (vector.kind === "actor") return decodeActor(bytes);
        if (vector.kind === "group") return decodeGroupId(bytes);
        if (vector.kind === "op") return decodeOperationId(bytes);
        if (vector.kind === "scalar") return decodeScalarId(bytes);
        throw new Error(`unknown identity byte-vector kind ${vector.kind}`);
      };
      expectCode(run, vector.code);
    }
  });

  it("rejects noncanonical text and numeric overflow", () => {
    for (const vector of vectors.invalidText) {
      const run = (): unknown => {
        if (vector.kind === "actor") return parseActorText(vector.value);
        if (vector.kind === "group") return parseGroupText(vector.value);
        if (vector.kind === "op") return parseOperationText(vector.value);
        throw new Error(`unknown identity text-vector kind ${vector.kind}`);
      };
      expectCode(run, vector.code);
    }
    const actorId = decodeActor(fromHex(vectors.valid[0]!.actorHex));
    expectCode(() => encodeGroupId({ actorId, counter: 1n << 64n }), "counterOverflow");
    expectCode(() => encodeOperationId({ actorId, counter: 0n, ordinal: 256 }), "ordinalOverflow");
    expectCode(
      () => encodeScalarId({ actorId, counter: 0n, ordinal: 0, scalarOffset: 32_768 }),
      "scalarOffsetOverflow",
    );
  });

  it("orders exact unsigned identities bytewise", () => {
    const byName = new Map(vectors.valid.map((vector) => [vector.name, vector]));
    const ordered = [...vectors.valid].sort((left, right) =>
      compareBytes(fromHex(left.groupHex), fromHex(right.groupHex)),
    );
    expect(ordered.map(({ name }) => name)).toEqual(vectors.ordering);
    for (const name of vectors.ordering) expect(byName.has(name)).toBe(true);
    expect(
      decodeGroupId(fromHex(byName.get("above-javascript-safe-integer")!.groupHex)).counter,
    ).toBe(9_007_199_254_740_993n);
  });

  it("orders operations by group bytes and then unsigned ordinal", () => {
    const ordered = [...vectors.operationOrdering.items].sort((left, right) =>
      compareBytes(fromHex(left.opHex), fromHex(right.opHex)),
    );
    expect(ordered.map(({ name }) => name)).toEqual(vectors.operationOrdering.expected);
  });

  it("matches domain-separated SHA-256 fingerprints", async () => {
    for (const vector of vectors.fingerprints) {
      const actual = await fingerprint(fromHex(vector.canonicalHex));
      expect(actual.length).toBe(vector.length);
      expect(hex(actual.digest)).toBe(vector.digestHex);
    }
    for (const vector of vectors.fingerprintComparisons) {
      expect(
        equalFingerprint(
          { length: vector.left.length, digest: fromHex(vector.left.digestHex) },
          { length: vector.right.length, digest: fromHex(vector.right.digestHex) },
        ),
      ).toBe(vector.expected);
    }
  });

  it("derives server-authenticated identity keys with exact UTF-8 framing", async () => {
    for (const vector of vectors.identityKeys) {
      const tokenIdentifier = fixtureText(vector.tokenIdentifier);
      expect(new TextEncoder().encode(tokenIdentifier).length).toBe(
        vector.tokenIdentifierUtf8Length,
      );
      const actual = await deriveIdentityKey(tokenIdentifier);
      expect(actual.slice(4)).toBe(vector.rawHex);
      expect(actual).toBe(vector.expected);
    }
  });

  it("derives every bounded authenticated outer-owner vector", async () => {
    const actual = new Map<string, string>();
    for (const vector of vectors.outerOwners) {
      const replayId = fixtureText(vector.replayId);
      expect(new TextEncoder().encode(replayId).length).toBe(vector.replayIdUtf8Length);
      actual.set(
        vector.name,
        await deriveOuterOwner({
          identityKey: await identityKeyForRaw(vector.identityKeyHex),
          replayId,
        }),
      );
      expect(actual.get(vector.name)).toBe(vector.expected);
    }
    expect(actual.get("baseline")).toBe(actual.get("stable-across-irrelevant-attempt-metadata"));
    expect(actual.get("baseline")).not.toBe(actual.get("different-replay"));
    expect(actual.get("baseline")).not.toBe(actual.get("different-authenticated-identity"));
  });

  it("derives every framed provisional-field-lineage vector", async () => {
    const actual = new Map<string, string>();
    for (const vector of vectors.provisionalLineages) {
      const mutationId = fixtureText(vector.mutationId);
      const table = fixtureText(vector.table);
      const field = fixtureText(vector.field);
      expect(new TextEncoder().encode(mutationId).length).toBe(vector.utf8Lengths.mutationId);
      expect(new TextEncoder().encode(table).length).toBe(vector.utf8Lengths.table);
      expect(new TextEncoder().encode(field).length).toBe(vector.utf8Lengths.field);
      actual.set(
        vector.name,
        await deriveProvisionalFieldLineage({
          identityKey: await identityKeyForRaw(vector.identityKeyHex),
          mutationId,
          insertOrdinal: vector.insertOrdinal,
          table,
          field,
        }),
      );
      expect(actual.get(vector.name)).toBe(vector.expected);
    }
    expect(actual.get("baseline")).toBe(actual.get("stable-across-irrelevant-attempt-metadata"));
    expect(actual.get("baseline")).not.toBe(actual.get("field-separation"));
    expect(actual.get("delimiter-ambiguous-left")).not.toBe(
      actual.get("delimiter-ambiguous-right"),
    );
  });

  it("rejects every derivation input one step beyond its byte or integer bound", async () => {
    for (const vector of vectors.invalidDerivations) {
      if (vector.kind === "identityKey") {
        await expectAsyncCode(
          () => deriveIdentityKey(fixtureText(vector.tokenIdentifier)),
          vector.code,
        );
      } else if (vector.kind === "outerOwner") {
        const identityKey = await identityKeyForRaw(vector.identityKeyHex);
        await expectAsyncCode(
          () =>
            deriveOuterOwner({
              identityKey,
              replayId: fixtureText(vector.replayId),
            }),
          vector.code,
        );
      } else {
        const identityKey = await identityKeyForRaw(vector.identityKeyHex);
        await expectAsyncCode(
          () =>
            deriveProvisionalFieldLineage({
              identityKey,
              mutationId: fixtureText(vector.mutationId),
              insertOrdinal: vector.insertOrdinal,
              table: fixtureText(vector.table),
              field: fixtureText(vector.field),
            }),
          vector.code,
        );
      }
    }
  });

  it("classifies lookup-scoped settlement metadata before epoch", async () => {
    const bytes = fromHex("00");
    const identityKey = await deriveIdentityKey(
      fixtureText(vectors.identityKeys[0]!.tokenIdentifier),
    );
    const outerOwner = await deriveOuterOwner({ identityKey, replayId: "replay:alpha" });
    const differentOuterOwner = await deriveOuterOwner({
      identityKey,
      replayId: "replay:beta",
    });
    const settled = {
      fingerprint: await fingerprint(bytes),
      outerOwner,
    } satisfies SettledIdentity;
    expect(settled).not.toHaveProperty("id");
    await expect(
      classifyRetry({
        settled,
        canonicalBytes: bytes,
        outerOwner,
        authoredEpoch: 1n,
        activeEpoch: 2n,
      }),
    ).resolves.toBe("duplicate");
    await expect(
      classifyRetry({
        settled,
        canonicalBytes: fromHex("01"),
        outerOwner,
        authoredEpoch: 1n,
        activeEpoch: 2n,
      }),
    ).resolves.toBe("identityConflict");
    await expect(
      classifyRetry({
        canonicalBytes: bytes,
        outerOwner,
        authoredEpoch: 1n,
        activeEpoch: 2n,
      }),
    ).resolves.toBe("staleEpoch");
    await expect(
      classifyRetry({
        settled,
        canonicalBytes: bytes,
        outerOwner: differentOuterOwner,
        authoredEpoch: 1n,
        activeEpoch: 1n,
      }),
    ).resolves.toBe("identityConflict");
  });

  it("mints from an injected 16-byte entropy provider without Math.random", () => {
    const previous = Math.random;
    Math.random = () => {
      throw new Error("Math.random must not be used");
    };
    try {
      const lengths: number[] = [];
      let call = 0;
      const actorId = mintActor((groupId) => {
        lengths.push(groupId.length);
        if (call++ > 0) groupId.set(fromHex("00112233445566778899aabbccddeeff"));
      });
      expect(lengths).toEqual([16, 16]);
      expect(hex(actorId)).toBe("00112233445566778899aabbccddeeff");
    } finally {
      Math.random = previous;
    }
  });

  it("fails closed when entropy repeatedly returns the forbidden actor", () => {
    let calls = 0;
    expectCode(
      () =>
        mintActor(() => {
          calls += 1;
        }),
      "entropyUnavailable",
    );
    expect(calls).toBe(16);
  });

  it("reserves the maximum counter once and then exhausts the actor", () => {
    expect(reserveGroupCounter(0xffff_ffff_ffff_ffffn)).toEqual({
      counter: 0xffff_ffff_ffff_ffffn,
      nextCounter: null,
    });
    expectCode(() => reserveGroupCounter(null), "counterExhausted");
  });
});
