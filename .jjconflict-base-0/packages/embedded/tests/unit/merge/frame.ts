import { describe, expect, it } from "vitest";

import { Frame, Update } from "../../../src/merge/frame.js";
import type { Operation } from "../../../src/merge/model.js";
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
      if (vector.expected.status === "valid") {
        // A create whose reference is published exactly once takes that publication as its owner,
        // which is the only way the container ever activates.
        for (const create of creates) expect(ownerOf(create)).not.toBe(create.id);
      } else {
        // Zero or several publications leave the create naming itself, which the validator refuses
        // rather than letting an ambiguous ownership reach the engine.
        for (const create of creates) expect(ownerOf(create)).toBe(create.id);
      }
    });
  }
});

const boundary = readMergeFixture<{
  cases: { name: string; frameHex: string; expected: { status: string; code?: string } }[];
}>("production-codec/boundary.json");

describe("every codec boundary", () => {
  it.each(boundary.cases)("$name", ({ frameHex, expected }) => {
    expect(read(frameHex)).toEqual(verdict(expected));
    if (expected.status === "valid")
      expect(Frame.decode(bytes(frameHex)).bytes).toEqual(bytes(frameHex));
  });
});

describe("one update", () => {
  it("refuses a malformed frame as a frame instead of re-reading it as a checkpoint", () => {
    const valid = corpus.groupCases.find((vector) => vector.expected.status === "valid");
    if (valid === undefined) throw new Error("the corpus holds a valid frame");
    const frame = bytes(valid.fullHex);
    frame[70] = 0xff;
    const refused = (() => {
      try {
        Update.decode(frame);
        return undefined;
      } catch (error) {
        return error instanceof Refusal ? error.code : String(error);
      }
    })();
    expect(refused).toBe("unknownTag");
  });
});
