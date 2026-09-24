import { decodeValue } from "../../testkit/merge/codec.js";
import { readMergeFixture } from "../../testkit/merge/fixture.js";
import { bytesFromHex } from "../../testkit/bytes.js";

import { describe, expect, it } from "vitest";

import { Frame, decodePrelude } from "../../../src/merge/frame.js";
import { hex } from "../../../src/merge/identity.js";
import { OPERATION_TYPES, decodeAuthored, encodeAuthored } from "../../../src/merge/operation.js";
import { ByteReader } from "../../../src/merge/bytes.js";
import { encodeValue } from "../../../src/merge/value.js";

const operations = readMergeFixture<{
  cases: { name: string; inputHex: string; expected: { status: string; type?: string } }[];
}>("production-codec/operation.json");
const values = readMergeFixture<{
  cases: { name: string; inputHex: string; expected: { status: string } }[];
}>("production-codec/value.json");
const valid = <T extends { expected: { status: string } }>(all: T[]): T[] =>
  all.filter((each) => each.expected.status === "valid");

describe("the operation encoder is the decoder's own grammar", () => {
  for (const scenario of valid(operations.cases)) {
    it(`re-encodes ${scenario.name} byte for byte`, () => {
      const decoded = decodeAuthored(new ByteReader(bytesFromHex(scenario.inputHex)));
      expect(decoded.type).toBe(scenario.expected.type);
      expect(hex(encodeAuthored(decoded))).toBe(scenario.inputHex);
    });
  }

  it("covers every operation type the wire defines", () => {
    const seen = new Set(
      valid(operations.cases)
        .map((each) => each.expected.type)
        .filter((type): type is string => type !== undefined),
    );
    expect([...seen].sort((left, right) => left.localeCompare(right))).toEqual(
      [...OPERATION_TYPES].sort((left, right) => left.localeCompare(right)),
    );
  });
});

describe("the value encoder is the decoder's own grammar", () => {
  for (const scenario of valid(values.cases)) {
    it(`re-encodes ${scenario.name} byte for byte`, () => {
      const decoded = decodeValue(bytesFromHex(scenario.inputHex));
      expect(decoded.status).toBe("valid");
      if (decoded.status !== "valid") return;
      expect(hex(encodeValue(decoded.value))).toBe(scenario.inputHex);
    });
  }
});

describe("authoring one atomic group", () => {
  const header = {
    groupId: new Uint8Array(24).fill(0x11),
    epoch: 3n,
    authorContextRoot: new Uint8Array(32).fill(0x22),
  };

  it("declares the length of the bytes it actually produced", () => {
    const frame = new Frame(header, [
      { type: "cellAssign", address: null, value: { kind: "string", value: "hi" } },
    ]).bytes;
    const prelude = decodePrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", declaredBytes: frame.length });
  });

  it("refuses a group with no operations", () => {
    expect(() => new Frame(header, [])).toThrow();
  });
});

describe("authoring a visibility control", () => {
  const header = {
    groupId: new Uint8Array(24).fill(0x55),
    epoch: 1n,
    authorContextRoot: new Uint8Array(32).fill(0x66),
  };

  it("is a group of exactly one operation", () => {
    const target = new Uint8Array(24).fill(0x77);
    const frame = new Frame(header, [
      { type: "groupVisibilityAssign", groupId: target, visible: false },
    ]).bytes;
    const prelude = decodePrelude(frame, frame.length);
    expect(prelude).toMatchObject({ status: "valid", operationCount: 1 });

    const [operation] = Frame.decode(frame).operations;
    // Hiding a group is never an incidental side effect of an edit about something else.
    expect(operation).toMatchObject({ type: "groupVisibilityAssign", visible: false });
    expect(hex((operation as { groupId: Uint8Array }).groupId)).toBe(hex(target));
  });

  it("distinguishes hiding from revealing", () => {
    const target = new Uint8Array(24).fill(0x77);
    expect(
      hex(
        new Frame(header, [{ type: "groupVisibilityAssign", groupId: target, visible: true }])
          .bytes,
      ),
    ).not.toBe(
      hex(
        new Frame(header, [{ type: "groupVisibilityAssign", groupId: target, visible: false }])
          .bytes,
      ),
    );
  });
});
