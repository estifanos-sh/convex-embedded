import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import {
  NORMALIZED_CAPSULE_LIMITS,
  normalizedCapsuleNodeRef,
  readNormalizedCapsuleFixture,
  type CapsuleNodeRef,
  type CapsuleOutcome,
} from "./support/normalized-capsule.js";

type Vector = {
  name: string;
  inputHex: string;
  nodeRef: CapsuleNodeRef;
  expected: CapsuleOutcome;
};

type Corpus = {
  format: string;
  bounds: {
    ownerPathBytesPerGroup: number;
    normalizedCapsuleBytes: number;
    conservativeDerivedCapsuleBytes: number;
    convexDocumentBytes: number;
  };
  derivation: Record<string, number>;
  cases: Vector[];
  invalidCases: Vector[];
};

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const corpus = JSON.parse(
  readFileSync(new URL("maintenance/normalized-capsule-v1.json", protocol), "utf8"),
) as Corpus;

function hex(bytes: Uint8Array): string {
  return Array.from(bytes, (byte) => byte.toString(16).padStart(2, "0")).join("");
}

function vu32(value: number): number[] {
  const bytes: number[] = [];
  do {
    let byte = value & 0x7f;
    value = Math.floor(value / 128);
    if (value !== 0) byte |= 0x80;
    bytes.push(byte);
  } while (value !== 0);
  return bytes;
}

function u64(value: number): number[] {
  return [0, 0, 0, 0, 0, 0, 0, value];
}

function group(): number[] {
  return [...Array<number>(16).fill(1), ...u64(1)];
}

function operation(ordinal: number): number[] {
  return [...group(), ordinal];
}

function frame(tag: number, payload: number[]): number[] {
  const body = [tag, ...payload];
  return [...vu32(body.length), ...body];
}

function stringBytes(value: Uint8Array): number[] {
  return [...vu32(value.length), ...value];
}

function ownerBoundCapsule(lastKeyBytes: number): string {
  const text = new TextEncoder();
  const full = new Uint8Array(1_024).fill(0x61);
  const paths = Array.from({ length: 4 }, (_, owner) =>
    Array.from({ length: 16 }, (_, segment) =>
      owner === 3 && segment === 15 ? new Uint8Array(lastKeyBytes).fill(0x62) : full,
    ),
  );
  const records: number[][] = [];
  for (let owner = 0; owner < 4; owner += 1) {
    const path = paths[owner]!;
    records.push(
      frame(0x81, [
        0,
        4 + owner,
        ...vu32(path.length),
        ...path.flatMap((key) => [0, ...stringBytes(key)]),
      ]),
    );
  }
  for (let owner = 0; owner < 4; owner += 1) {
    let value = [7, ...operation(owner)];
    for (const key of [...paths[owner]!].reverse()) {
      value = [9, 1, ...stringBytes(key), ...value];
    }
    records.push(frame(0x82, [0, ...value]));
  }
  const fieldLineageKey = Uint8Array.from(
    "0a0cafd1cf2810534475fe1730bd9bdc34b24bed9499b60ca24eb02355f6fa21"
      .match(/../gu)!
      .map((byte) => Number.parseInt(byte, 16)),
  );
  return hex(
    Uint8Array.from([
      ...text.encode("convex-crdt/normalized-capsule/v1\0"),
      ...fieldLineageKey,
      ...u64(7),
      ...group(),
      1,
      ...vu32(records.length),
      ...records.flat(),
    ]),
  );
}

describe("normalized capsule codec one", () => {
  it("executes every exact valid byte and NodeRef vector", () => {
    expect(corpus.format).toBe("convex-crdt-normalized-capsule-vectors/v1");
    for (const vector of corpus.cases) {
      expect(readNormalizedCapsuleFixture(vector.inputHex, vector.nodeRef), vector.name).toEqual(
        vector.expected,
      );
    }
  });

  it("rejects every exact invalid mutation at its registered precedence", () => {
    for (const vector of corpus.invalidCases) {
      expect(readNormalizedCapsuleFixture(vector.inputHex, vector.nodeRef), vector.name).toEqual(
        vector.expected,
      );
    }
  });

  it("derives the conservative capsule ceiling from earlier exact meters", () => {
    expect(Object.values(corpus.derivation).reduce((sum, value) => sum + value, 0)).toBe(
      corpus.bounds.conservativeDerivedCapsuleBytes,
    );
    expect(corpus.bounds.normalizedCapsuleBytes).toBeGreaterThanOrEqual(
      corpus.bounds.conservativeDerivedCapsuleBytes,
    );
    expect(corpus.bounds.normalizedCapsuleBytes).toBeLessThan(corpus.bounds.convexDocumentBytes);
    expect(corpus.bounds).toMatchObject({
      ownerPathBytesPerGroup: NORMALIZED_CAPSULE_LIMITS.ownerPathBytesPerGroup,
      normalizedCapsuleBytes: NORMALIZED_CAPSULE_LIMITS.normalizedCapsuleBytes,
    });
  });

  it("accepts exactly 64 KiB of derived owner paths", () => {
    const inputHex = ownerBoundCapsule(828);
    const result = readNormalizedCapsuleFixture(inputHex, normalizedCapsuleNodeRef(inputHex));
    expect(result).toMatchObject({ status: "valid", ownerPathBytes: 65_536 });
  });

  it("rejects the next owner-path byte before semantic publication checks", () => {
    const inputHex = ownerBoundCapsule(829);
    const result = readNormalizedCapsuleFixture(inputHex, normalizedCapsuleNodeRef(inputHex));
    expect(result).toEqual({
      status: "rejected",
      code: "limitExceeded",
      meter: "ownerPathBytesPerGroup",
    });
  });

  it("rejects a capsule one byte above the 576 KiB physical row limit", () => {
    const inputHex = "00".repeat(NORMALIZED_CAPSULE_LIMITS.normalizedCapsuleBytes + 1);
    expect(readNormalizedCapsuleFixture(inputHex, normalizedCapsuleNodeRef(inputHex))).toEqual({
      status: "rejected",
      code: "limitExceeded",
      meter: "normalizedCapsuleBytes",
    });
  });
});
