import { describe, expect, it } from "vitest";

import { Frame } from "../../../src/merge/frame.js";
import type { AuthoredOperation } from "../../../src/merge/operation.js";
import type { MergeValue } from "../../../src/merge/value.js";
import type { Operation, Scenario } from "../../../src/merge/model.js";
import { validate } from "../../testkit/merge/validate.js";
import { Refusal } from "../../../src/merge/refusal.js";
import { readMergeFixture } from "../../testkit/merge/fixture.js";
import { bytesFromHex as bytes } from "../../testkit/bytes.js";

/**
 * Drives the bridge between one complete `group` frame and the readable model the merge engine
 * and the validator evaluate.
 *
 * The prelude and the operation bodies are checked in isolation elsewhere; what only shows up on a
 * whole frame is the seam between them — a declared length that the body does not fill, an
 * operation suffix past the declared count, and the container owner the frame never carries and the
 * decoder has to derive from the one publication of that reference.
 */
const corpus = readMergeFixture<{
  groupCases: {
    name: string;
    fullHex: string;
    expected: { status: string; code?: string; meter?: string };
  }[];
  semanticCases: {
    name: string;
    rootKind: string;
    fullHex: string;
    expected: { status: string; code?: string; cause?: string };
  }[];
}>("production-codec/operation.json");

const observationCorpus = readMergeFixture<{
  cases: { name: string; expectedGroupHex: string }[];
}>("observation/cases.json");

const read = (hex: string): { status: string; code?: string } => {
  try {
    Frame.decode(bytes(hex));
    return { status: "valid" };
  } catch (error) {
    if (error instanceof Refusal) return { status: "rejected", code: error.code };
    // A prelude refusal is reported as a message rather than as a `Refusal`, because the prelude
    // decoder returns its verdict and the frame decoder is the one that has to throw.
    const prefix = "merge group is not canonical: ";
    if (error instanceof Error && error.message.startsWith(prefix)) {
      return { status: "rejected", code: error.message.slice(prefix.length) };
    }
    throw error;
  }
};

/**
 * Only the status and the code, because neither of the other two keys the corpus writes here is
 * this decoder's to answer. `allocations` is an instrumentation count the reference decoder keeps
 * and this one does not, and `meter` names the reference limit enforcer's bound — the shipped
 * prelude decoder names no meter for an over-count, which is also how the same refusal is written
 * in `production-codec/prelude.json`.
 */
const verdict = (expected: { status: string; code?: string }): { status: string; code?: string } =>
  expected.code === undefined
    ? { status: expected.status }
    : { status: expected.status, code: expected.code };

describe("one complete group frame", () => {
  it("reads or refuses every corpus frame, with its exact code", () => {
    expect(corpus.groupCases.length).toBeGreaterThan(0);
    for (const vector of corpus.groupCases) {
      expect(read(vector.fullHex), vector.name).toEqual(verdict(vector.expected));
    }
  });

  it("resolves nested container reference kinds from their creates", () => {
    const vector = observationCorpus.cases[0]!;
    const operations = Frame.decode(bytes(vector.expectedGroupHex)).group.operations;
    const root = operations.find((operation) => operation.type === "mapAssign");
    expect(root && "value" in root ? root.value : undefined, vector.name).toMatchObject({
      type: "container",
      kind: "tree",
    });
    const tree = operations.find((operation) => operation.type === "treeInsert");
    expect(tree && "value" in tree ? tree.value : undefined, vector.name).toMatchObject({
      type: "object",
      entries: [{ key: "title", value: { type: "container", kind: "text" } }],
    });
  });
});

const ownerOf = (operation: Operation): string => {
  if (operation.type !== "containerCreate") throw new Error(`${operation.type} owns nothing`);
  return operation.owner.operationId;
};

describe("the container owner a frame does not carry", () => {
  for (const vector of corpus.semanticCases) {
    it(vector.name, () => {
      const decoded = Frame.decode(bytes(vector.fullHex));
      const creates = decoded.group.operations.filter(
        (operation) => operation.type === "containerCreate",
      );
      expect(creates.length, vector.name).toBeGreaterThan(0);
      const scenario = {
        epoch: decoded.group.epoch,
        containers: [{ id: "", kind: vector.rootKind }],
        groups: [decoded.group],
      } as unknown as Scenario;
      if (vector.expected.status === "valid") {
        // A create whose reference is published exactly once takes that publication as its owner,
        // which is the only way the container ever activates.
        for (const create of creates) expect(ownerOf(create)).not.toBe(create.id);
        expect(validate(scenario), vector.name).toEqual({ status: "ok" });
      } else {
        // Zero or several publications leave the create naming itself, which the validator refuses
        // rather than letting an ambiguous ownership reach the engine.
        for (const create of creates) expect(ownerOf(create)).toBe(create.id);
        expect(validate(scenario).status, vector.name).toBe("rejected");
      }
    });
  }
});

/**
 * Every operation arm with every value kind, authored and read back: the bytes are the source
 * for a decoded frame, so what the decoder reports must be exactly what the author wrote.
 */
describe("a frame authored from every operation reads back as itself", () => {
  const id = (actor: number, counter: number, ordinal: number): Uint8Array => {
    const out = new Uint8Array(25);
    out.fill(actor, 0, 16);
    new DataView(out.buffer).setBigUint64(16, BigInt(counter), false);
    out[24] = ordinal;
    return out;
  };
  const scalar = (actor: number, counter: number, offset: number): Uint8Array => {
    const out = new Uint8Array(27);
    out.set(id(actor, counter, 0));
    new DataView(out.buffer).setUint16(25, offset, false);
    return out;
  };
  const text = (value: string): Uint8Array => new TextEncoder().encode(value);
  const value: MergeValue = {
    kind: "object",
    entries: [
      { key: "", value: { kind: "null" } },
      { key: "a", value: { kind: "boolean", value: true } },
      { key: "b", value: { kind: "boolean", value: false } },
      { key: "c", value: { kind: "string", value: "é \u{1F600} \u{10FFFF}" } },
      { key: "d", value: { kind: "bigint", value: -(1n << 255n) } },
      { key: "e", value: { kind: "bigint", value: 0n } },
      { key: "f", value: { kind: "number", bits: 0x8000_0000_0000_0000n } },
      { key: "g", value: { kind: "number", bits: 0x7ff8_0000_0000_0000n } },
      { key: "h", value: { kind: "number", bits: 0x7ff0_0000_0000_0000n } },
      { key: "i", value: { kind: "number", bits: 0x0000_0000_0000_0001n } },
      { key: "j", value: { kind: "bytes", value: new Uint8Array([0, 255]) } },
      { key: "k", value: { kind: "bytes", value: new Uint8Array() } },
      { key: "l", value: { kind: "container", operationId: id(3, 4, 5) } },
      { key: "m", value: { kind: "array", items: [{ kind: "array", items: [] }] } },
      { key: "n", value: { kind: "object", entries: [] } },
    ],
  };
  const address = id(1, 2, 0);
  const operations: AuthoredOperation[] = [
    { type: "containerCreate", kind: 6 },
    { type: "groupVisibilityAssign", groupId: id(1, 1, 0).subarray(0, 24), visible: false },
    { type: "registerAssign", address: null, value },
    { type: "setAdd", address, value },
    { type: "setRetract", address, value },
    { type: "countAdd", address: null, delta: -(1n << 255n) },
    { type: "mapAssign", address, key: text(""), value },
    { type: "mapRetract", address, key: text("k\u{1F600}") },
    { type: "sequenceInsert", address, after: null, value },
    { type: "sequenceMove", address, elementId: id(1, 2, 1), after: id(1, 2, 2) },
    { type: "sequenceRetract", address, elementId: id(1, 2, 1) },
    { type: "textInsert", address: null, after: scalar(1, 2, 65535), text: text("\u{10FFFF}") },
    { type: "textRetract", address, scalarIds: [scalar(1, 2, 0), scalar(1, 2, 1)] },
    {
      type: "textMarkAssign",
      address,
      scalarIds: [scalar(1, 2, 0)],
      key: text("bold"),
      value,
      affinity: 3,
    },
    { type: "textMarkRetract", address, scalarIds: [scalar(2, 1, 7)], key: text(""), affinity: 0 },
    { type: "treeInsert", address, parent: null, after: null, value },
    { type: "treeMove", address, nodeId: id(1, 2, 3), parent: id(1, 2, 4), after: id(1, 2, 5) },
    { type: "treeRetract", address: null, nodeId: id(1, 2, 3) },
  ];
  const header = {
    groupId: id(1, 9, 0).subarray(0, 24),
    epoch: (1n << 64n) - 1n,
    authorContextRoot: new Uint8Array(32).fill(0xab),
    authorContext: [
      { actor: new Uint8Array(16).fill(1), counter: 9n, height: 2n },
      { actor: new Uint8Array(16).fill(2), counter: (1n << 64n) - 1n, height: (1n << 64n) - 1n },
    ],
  };

  it("decodes to the header and operations it was authored from", () => {
    const authored = new Frame(header, operations);
    const decoded = Frame.decode(authored.bytes);
    expect(decoded.operations).toEqual(operations);
    expect(decoded.groupId).toEqual(header.groupId);
    expect(decoded.epoch).toBe(header.epoch);
    expect(decoded.context.leaves).toEqual(header.authorContext);
    expect(decoded.bytes).toEqual(authored.bytes);
    expect(new Frame(header, decoded.operations).bytes).toEqual(authored.bytes);
  });
});
