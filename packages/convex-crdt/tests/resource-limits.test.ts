import { describe, expect, it } from "vitest";

import type { CanonicalValue, Group, Operation } from "../src/conformance.js";
import { decodeGroup, encodeGroup } from "./support/reference-codec.js";
import {
  bigintMaximum,
  enforceNumber,
  enforceUnsigned,
  LimitExceeded,
  limits,
  measureGroup,
  numberMaximum,
  rule,
} from "./support/limits.js";

function captureLimit(run: () => void): LimitExceeded {
  try {
    run();
  } catch (error) {
    if (error instanceof LimitExceeded) return error;
    throw error;
  }
  throw new Error("expected limitExceeded");
}

function baseGroup(operation: Operation): Group {
  return {
    id: "a:1",
    actorId: "a",
    counter: "1",
    epoch: "1",
    dependencyGroupIds: [],
    operations: [operation],
  };
}

function valueGroup(value: CanonicalValue): Group {
  return baseGroup({ type: "registerAssign", id: "a:1:0", containerId: "value", value });
}

function countOperations(length: number, distinctContainers = false): Group {
  return {
    ...baseGroup({ type: "countAdd", id: "a:1:0", containerId: "count", delta: "0" }),
    operations: Array.from({ length }, (_, index) => ({
      type: "countAdd" as const,
      id: `a:1:${index}`,
      containerId: distinctContainers ? `count${index}` : "count",
      delta: "0",
    })),
  };
}

function nestedValue(levels: number): CanonicalValue {
  let value: CanonicalValue = { type: "null" };
  for (let index = 0; index < levels; index += 1) value = { type: "array", items: [value] };
  return value;
}

function zeroBase64(bytes: number): string {
  const complete = Math.floor(bytes / 3);
  const remainder = bytes % 3;
  return "AAAA".repeat(complete) + (remainder === 0 ? "" : remainder === 1 ? "AA==" : "AAA=");
}

function referenceIds(length: number, operation: number): string[] {
  return Array.from({ length }, (_, index) => `r:${operation}:0/${index}`);
}

function textRetractGroup(lengths: readonly number[]): Group {
  return {
    ...baseGroup({ type: "textRetract", id: "a:1:0", containerId: "text", scalarIds: [] }),
    operations: lengths.map((length, index) => ({
      type: "textRetract" as const,
      id: `a:1:${index}`,
      containerId: "text",
      scalarIds: referenceIds(length, index + 1),
    })),
  };
}

function textInsertGroup(lengths: readonly number[]): Group {
  return {
    ...baseGroup({
      type: "textInsert",
      id: "a:1:0",
      containerId: "text",
      afterScalarId: null,
      text: "x",
    }),
    operations: lengths.map((length, index) => ({
      type: "textInsert" as const,
      id: `a:1:${index}`,
      containerId: "text",
      afterScalarId: null,
      text: "x".repeat(length),
    })),
  };
}

function contentGroup(bytes: number): Group {
  const group = valueGroup({ type: "string", value: "" });
  const base = measureGroup(group).authoredContentBytes;
  if (bytes < base) throw new Error("content fixture is smaller than its metadata");
  const operation = group.operations[0]!;
  if (operation.type !== "registerAssign")
    throw new Error("content fixture changed operation kind");
  operation.value = { type: "string", value: "x".repeat(bytes - base) };
  return group;
}

function rawBoundaryGroup(): { group: Group; bytes: Uint8Array } {
  const maximum = numberMaximum("rawGroupBytes");
  const group = valueGroup({ type: "string", value: "" });
  const operation = group.operations[0]!;
  if (operation.type !== "registerAssign") throw new Error("raw fixture changed operation kind");
  let contentLength = maximum - encodeGroup(group).byteLength;
  for (let attempt = 0; attempt < 4; attempt += 1) {
    operation.value = { type: "string", value: "x".repeat(contentLength) };
    const bytes = encodeGroup(group);
    if (bytes.byteLength === maximum) return { group, bytes };
    contentLength += maximum - bytes.byteLength;
  }
  throw new Error("could not construct exact rawGroupBytes fixture");
}

function declaredOperations(count: number): Uint8Array {
  const bytes = [0x43, 0x43, 0x52, 0x44, 1, 1, 0x61, 1, 0x31, 1, 0x31, 0];
  let remaining = count;
  do {
    const next = remaining % 128;
    remaining = Math.floor(remaining / 128);
    bytes.push(remaining === 0 ? next : next | 0x80);
  } while (remaining !== 0);
  return Uint8Array.from(bytes);
}

function expectGroupBoundary(
  name: string,
  build: (maximum: number, oneOver: boolean) => Group,
): void {
  const maximum = numberMaximum(name);
  expect(() => measureGroup(build(maximum, false)), `${name} exact boundary`).not.toThrow();
  expect(
    captureLimit(() => measureGroup(build(maximum, true))),
    `${name} one over`,
  ).toMatchObject({
    code: "limitExceeded",
    limit: name,
    actual: maximum + 1,
    maximum,
  });
}

describe("v1 decoded CRDT resource boundaries", () => {
  it("matches the Convex and Embedded envelopes", () => {
    expect(limits.format).toBe("convex-crdt-limits/v1");
    expect(limits.rejectionCode).toBe("limitExceeded");
    expect(numberMaximum("rawPushCrdtBytes")).toBe(1 << 20);
    expect(numberMaximum("rawGroupBytes")).toBe(1 << 18);
    expect(numberMaximum("arrayItems")).toBe(8192);
    expect(numberMaximum("objectEntries")).toBe(1024);
    expect(numberMaximum("valueNesting")).toBe(16);
  });

  it("accepts the exact operations boundary and rejects one over", () => {
    expectGroupBoundary("operationsPerGroup", (maximum, over) =>
      countOperations(maximum + Number(over)),
    );
  });

  it("accepts the exact dependency boundary and rejects one over", () => {
    expectGroupBoundary("dependencyGroupIdsPerGroup", (maximum, over) => ({
      ...valueGroup({ type: "null" }),
      dependencyGroupIds: Array.from(
        { length: maximum + Number(over) },
        (_, index) => `d${index}:1`,
      ),
    }));
  });

  it("accepts the exact touched-containerId boundary and rejects one over", () => {
    expectGroupBoundary("containersTouchedPerGroup", (maximum, over) =>
      countOperations(maximum + Number(over), true),
    );
  });

  it("accepts exact actorId and identifier byte boundaries and rejects one over", () => {
    expectGroupBoundary("actorUtf8Bytes", (maximum, over) => {
      const actorId = "a".repeat(maximum + Number(over));
      return { ...valueGroup({ type: "null" }), actorId, id: `${actorId}:1` };
    });
    expectGroupBoundary("identifierUtf8Bytes", (maximum, over) =>
      baseGroup({
        type: "registerAssign",
        id: "a:1:0",
        containerId: "c".repeat(maximum + Number(over)),
        value: { type: "null" },
      }),
    );
  });

  it("accepts the exact map/object key byte boundary and rejects one over", () => {
    expectGroupBoundary("mapAndObjectKeyUtf8Bytes", (maximum, over) =>
      baseGroup({
        type: "mapAssign",
        id: "a:1:0",
        containerId: "map",
        key: "k".repeat(maximum + Number(over)),
        value: { type: "null" },
      }),
    );
  });

  it("accepts exact unsigned counters and epochs and rejects one over", () => {
    for (const name of ["counter", "epoch"] as const) {
      const maximum = bigintMaximum(name);
      const boundary = valueGroup({ type: "null" });
      boundary[name] = maximum.toString();
      if (name === "counter") boundary.id = `a:${maximum}`;
      expect(() => measureGroup(boundary)).not.toThrow();

      const over = structuredClone(boundary);
      over[name] = (maximum + 1n).toString();
      if (name === "counter") over.id = `a:${maximum + 1n}`;
      expect(captureLimit(() => measureGroup(over))).toMatchObject({
        code: "limitExceeded",
        limit: name,
        actual: (maximum + 1n).toString(),
        maximum: maximum.toString(),
      });
    }
  });

  it("accepts the exact integer digit boundary and rejects one over", () => {
    expectGroupBoundary("integerDecimalDigits", (maximum, over) =>
      baseGroup({
        type: "countAdd",
        id: "a:1:0",
        containerId: "count",
        delta: over
          ? "1".repeat(maximum + 1)
          : "115792089237316195423570985008687907853269984665640564039457584007913129639935",
      }),
    );
  });

  it("accepts signed 256-bit magnitude and rejects both signs one over", () => {
    const maximum =
      "115792089237316195423570985008687907853269984665640564039457584007913129639935";
    const over = "115792089237316195423570985008687907853269984665640564039457584007913129639936";
    for (const sign of ["", "-"]) {
      expect(() =>
        measureGroup(
          baseGroup({
            type: "countAdd",
            id: "a:1:0",
            containerId: "count",
            delta: `${sign}${maximum}`,
          }),
        ),
      ).not.toThrow();
      expect(
        captureLimit(() =>
          measureGroup(
            baseGroup({
              type: "countAdd",
              id: "a:1:0",
              containerId: "count",
              delta: `${sign}${over}`,
            }),
          ),
        ),
      ).toMatchObject({ limit: "integerMagnitudeBytes", actual: 33, maximum: 32 });
    }
  });

  it("accepts exact value nesting, array, and object boundaries and rejects one over", () => {
    expectGroupBoundary("valueNesting", (maximum, over) =>
      valueGroup(nestedValue(maximum + Number(over))),
    );
    expectGroupBoundary("arrayItems", (maximum, over) =>
      valueGroup({
        type: "array",
        items: Array.from({ length: maximum + Number(over) }, () => ({ type: "null" })),
      }),
    );
    expectGroupBoundary("objectEntries", (maximum, over) =>
      valueGroup({
        type: "object",
        entries: Array.from({ length: maximum + Number(over) }, (_, index) => ({
          key: `k${index.toString().padStart(4, "0")}`,
          value: { type: "null" },
        })),
      }),
    );
  });

  it("accepts the exact canonical-nodeId boundary and rejects one over", () => {
    expectGroupBoundary("canonicalValueNodesPerGroup", (maximum, over) => {
      if (maximum !== 8193) throw new Error("canonical nodeId fixture expects the registered 8193");
      const items: CanonicalValue[] = Array.from({ length: 8191 }, () => ({ type: "null" }));
      items.push({ type: "array", items: over ? [{ type: "null" }] : [] });
      return valueGroup({ type: "array", items });
    });
  });

  it("accepts exact decoded-byte and aggregate authored-content boundaries and rejects one over", () => {
    expectGroupBoundary("decodedByteStringBytesPerLeaf", (maximum, over) =>
      valueGroup({
        type: "bytes",
        base64: zeroBase64(maximum + Number(over)),
      }),
    );
    expectGroupBoundary("decodedAuthoredContentBytesPerGroup", (maximum, over) =>
      contentGroup(maximum + Number(over)),
    );
  });

  it("accepts exact per-operation and per-group text scalar boundaries and rejects one over", () => {
    expectGroupBoundary("textScalarsPerOperation", (maximum, over) =>
      textInsertGroup([maximum + Number(over)]),
    );
    expectGroupBoundary("textScalarsPerGroup", (maximum, over) => {
      const first = Math.floor(maximum / 3);
      const second = Math.floor(maximum / 3);
      return textInsertGroup([first, second, maximum - first - second + Number(over)]);
    });
  });

  it("accepts exact per-operation and per-group reference boundaries and rejects one over", () => {
    expectGroupBoundary("referencedIdsPerOperation", (maximum, over) =>
      textRetractGroup([maximum + Number(over)]),
    );
    expectGroupBoundary("referencedIdsPerGroup", (maximum, over) => {
      const first = Math.floor(maximum / 3);
      const second = Math.floor(maximum / 3);
      return textRetractGroup([first, second, maximum - first - second + Number(over)]);
    });
  });
});

describe("v1 batch and engine-meter boundaries", () => {
  for (const name of [
    "groupsPerPush",
    "pendingGroupsPerField",
    "dependencyActivationsPerDelivery",
    "treeCycleStepsPerDelivery",
  ]) {
    it(`${name} accepts its exact boundary and rejects one over`, () => {
      const maximum = numberMaximum(name);
      expect(() => enforceNumber(name, maximum)).not.toThrow();
      expect(captureLimit(() => enforceNumber(name, maximum + 1))).toMatchObject({
        code: "limitExceeded",
        limit: name,
        actual: maximum + 1,
        maximum,
      });
    });
  }

  it("causalHeight accepts exact u64 and rejects one over", () => {
    const maximum = bigintMaximum("causalHeight");
    expect(() => enforceUnsigned("causalHeight", maximum.toString())).not.toThrow();
    expect(
      captureLimit(() => enforceUnsigned("causalHeight", (maximum + 1n).toString())),
    ).toMatchObject({
      code: "limitExceeded",
      limit: "causalHeight",
      actual: (maximum + 1n).toString(),
      maximum: maximum.toString(),
    });
  });
});

describe("v1 hostile codec boundaries", () => {
  it("checks rawGroupBytes before decoding any malformed payload", () => {
    const maximum = numberMaximum("rawGroupBytes");
    const { group, bytes } = rawBoundaryGroup();
    expect(bytes).toHaveLength(maximum);
    expect(decodeGroup(bytes)).toEqual(group);

    const oneOver = new Uint8Array(maximum + 1);
    oneOver.set(bytes);
    expect(captureLimit(() => decodeGroup(oneOver))).toMatchObject({
      code: "limitExceeded",
      limit: "rawGroupBytes",
      actual: maximum + 1,
      maximum,
    });

    const invalidMagic = new Uint8Array(maximum + 1);
    expect(captureLimit(() => decodeGroup(invalidMagic))).toMatchObject({
      limit: "rawGroupBytes",
    });
  });

  it("rejects a hostile declared operation count before truncation or allocation", () => {
    const maximum = numberMaximum("operationsPerGroup");
    expect(captureLimit(() => decodeGroup(declaredOperations(maximum + 1)))).toMatchObject({
      code: "limitExceeded",
      limit: "operationsPerGroup",
      actual: maximum + 1,
      maximum,
    });
  });

  it("enforces declared collection counts and decoded aggregate work in the codec", () => {
    const arrayMaximum = numberMaximum("arrayItems");
    const oversizedArray = valueGroup({
      type: "array",
      items: Array.from({ length: arrayMaximum + 1 }, () => ({ type: "null" })),
    });
    expect(captureLimit(() => decodeGroup(encodeGroup(oversizedArray)))).toMatchObject({
      limit: "arrayItems",
      actual: arrayMaximum + 1,
    });

    const nodeMaximum = numberMaximum("canonicalValueNodesPerGroup");
    const aggregate = valueGroup({
      type: "array",
      items: [
        ...Array.from({ length: nodeMaximum - 2 }, () => ({ type: "null" }) as const),
        { type: "array", items: [{ type: "null" }] },
      ],
    });
    expect(captureLimit(() => decodeGroup(encodeGroup(aggregate)))).toMatchObject({
      limit: "canonicalValueNodesPerGroup",
      actual: nodeMaximum + 1,
    });
  });

  it("registers the remaining push byte ceiling without substituting JSON length", () => {
    expect(rule("rawGroupBytes")).toEqual({
      maximum: 262144,
      unit: "bytes",
      enforcedAt: "codec",
    });
    expect(rule("rawPushCrdtBytes")).toEqual({
      maximum: 1048576,
      unit: "bytes",
      enforcedAt: "codec",
    });
    expect(
      JSON.stringify(contentGroup(numberMaximum("decodedAuthoredContentBytesPerGroup"))).length,
    ).not.toBe(numberMaximum("rawGroupBytes"));
  });

  it("assigns every registered limit to an executable enforcement layer", () => {
    expect(
      Object.entries(limits.limits).filter(
        ([, value]) =>
          ![
            "codec",
            "decoded-batch",
            "decoded-group",
            "engine-meter",
            "readable-test-decoder",
            "order-topology",
            "normalized-encoder",
          ].includes(value.enforcedAt),
      ),
    ).toEqual([]);
  });
});
