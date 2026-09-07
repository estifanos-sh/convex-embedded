import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { decodeAddress, encodeAddress, OPERATION_ID_BYTES } from "../../../src/kernel/address.js";
import { CHANGE_LIMITS } from "../../../src/kernel/change.js";
import { OWNER_DEPTH_MAX } from "../../../src/kernel/changeitem.js";
import { MAX_SCALAR_OFFSET } from "../../../src/kernel/position.js";
import { PAGE_MAX_ITEMS, VALUE_MAX_BYTES } from "../../../src/kernel/read.js";
import { MAX_COUNTER } from "../../../src/kernel/writer.js";

const protocol = new URL("../../../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): any => JSON.parse(readFileSync(new URL(path, protocol), "utf8"));

const addresses = readJson("production-codec/container-address.json") as {
  cases: { name: string; inputHex: string; expected: Record<string, string> }[];
};
const limits = readJson("limits.json") as {
  rejectionCode: string;
  limits: Record<string, { maximum: number | string; unit: string; enforcedAt: string }>;
  legacyOracleLimits: { status: string; limits: Record<string, unknown> };
};

const bytes = (text: string): Uint8Array =>
  Uint8Array.from(text.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

describe("a production container address", () => {
  for (const scenario of addresses.cases) {
    it(scenario.name, () => {
      expect(decodeAddress(bytes(scenario.inputHex))).toEqual(scenario.expected);
    });
  }

  it("refuses an unknown tag before reading anything past it", () => {
    // Whatever follows an unknown tag is not a length, an identity, or a suffix — it is bytes whose
    // meaning depended on the tag that was not understood.
    const unknown = addresses.cases.find((each) => each.expected.code === "unknownTag")!;
    expect(unknown.inputHex.length).toBeGreaterThan(2);
    expect(decodeAddress(bytes(unknown.inputHex.slice(0, 2)))).toEqual(unknown.expected);
  });

  it("reports an impossible identity ahead of an unread suffix", () => {
    // Both hold for this input. A suffix might be a framing mistake the caller can fix; a zero
    // actor means the address names nothing whatever else is repaired.
    const both = addresses.cases.find((each) => each.name.includes("precedes trailing"))!;
    expect(both.expected.code).toBe("zeroActor");
  });

  it("round-trips both kinds", () => {
    expect(decodeAddress(encodeAddress(null))).toEqual({ status: "valid", kind: "root" });
    const operation = new Uint8Array(OPERATION_ID_BYTES).fill(0xab);
    const encoded = encodeAddress(operation);
    expect(decodeAddress(encoded)).toMatchObject({ status: "valid", kind: "dynamic" });
    // One byte short of the identity is truncated, one byte over is a suffix; the width is exact.
    expect(decodeAddress(encoded.subarray(0, encoded.length - 1))).toMatchObject({
      code: "truncated",
    });
    expect(decodeAddress(new Uint8Array([...encoded, 0]))).toMatchObject({ code: "trailingBytes" });
  });
});

describe("the v1 limits this kernel enforces", () => {
  /** Each entry pairs a registered limit with the constant the kernel actually holds it at. */
  const held: Record<string, number | bigint | string> = {
    counter: MAX_COUNTER.toString(),
    encodedValueBytesPerValue: VALUE_MAX_BYTES,
    dynamicContainerOwnerDepth: OWNER_DEPTH_MAX,
    textScalarsPerOperation: MAX_SCALAR_OFFSET + 1,
    normalizedCapsuleBytes: 589_824,
  };

  for (const [name, value] of Object.entries(held)) {
    it(`holds ${name} at its registered maximum`, () => {
      const registered = limits.limits[name];
      expect(registered, name).toBeDefined();
      expect(String(value)).toBe(String(registered!.maximum));
    });
  }

  it("bounds a change page and its version by the registered page limits", () => {
    // The journal's own bounds are separate from the wire limits, but the two must not disagree
    // about what one page may return.
    expect(CHANGE_LIMITS.pageItems).toBe(PAGE_MAX_ITEMS);
    expect(CHANGE_LIMITS.ownerDepth).toBe(
      Number(limits.limits.dynamicContainerOwnerDepth!.maximum),
    );
  });

  it("names one rejection code for every limit", () => {
    // A limit is a closed disposition rather than a diagnosis: which limit was crossed travels in
    // the message, not in a wider set of codes.
    expect(limits.rejectionCode).toBe("limitExceeded");
    expect(Object.keys(limits.limits).length).toBeGreaterThan(20);
  });

  it("keeps the readable oracle's limits out of the normative set", () => {
    // The oracle bounds work a production engine does not do at all, so promoting them would make
    // the kernel enforce a shape it never builds.
    expect(limits.legacyOracleLimits.status).toBe("nonnormative-readable-oracle-only");
    for (const name of Object.keys(limits.legacyOracleLimits.limits)) {
      expect(limits.limits[name], name).toBeUndefined();
    }
  });

  it("enforces each limit where its value can first be known", () => {
    // A byte ceiling belongs to the codec, a per-group count to the decoded group, and a per-push
    // aggregate to the decoded batch. Checking a batch bound at the codec would mean metering a
    // whole push before decoding any of it.
    const stages = new Set(Object.values(limits.limits).map((limit) => limit.enforcedAt));
    expect(stages).toContain("codec");
    expect(stages).toContain("decoded-group");
    expect(stages).toContain("decoded-batch");
    for (const [name, limit] of Object.entries(limits.limits)) {
      if (name.endsWith("PerPush")) {
        expect(["decoded-batch", "engine-meter", "codec"], name).toContain(limit.enforcedAt);
      }
    }
  });
});
