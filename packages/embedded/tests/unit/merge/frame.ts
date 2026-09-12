import { readFileSync } from "node:fs";

import { describe, expect, it } from "vitest";

import { decodeFrame } from "../../../src/merge/frame.js";
import { type Operation } from "../../../src/merge/engine.js";
import { validate } from "../../testkit/merge/validate.js";
import type { Scenario } from "../../../src/merge/state.js";
import { Refusal } from "../../../src/merge/value.js";

/**
 * Drives the bridge between one complete `group` frame and the readable model the merge engine
 * and the validator evaluate.
 *
 * The prelude and the operation bodies are checked in isolation elsewhere; what only shows up on a
 * whole frame is the seam between them — a declared length that the body does not fill, an
 * operation suffix past the declared count, and the container owner the frame never carries and the
 * decoder has to derive from the one publication of that reference.
 */
const corpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/merge/production-codec/operation.json", import.meta.url),
    "utf8",
  ),
) as {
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
};

const observationCorpus = JSON.parse(
  readFileSync(
    new URL("../../../../../protocol/merge/observation/cases.json", import.meta.url),
    "utf8",
  ),
) as { cases: { name: string; expectedGroupHex: string }[] };

const bytes = (hex: string): Uint8Array =>
  Uint8Array.from(hex.match(/../gu) ?? [], (pair) => Number.parseInt(pair, 16));

const read = (hex: string): { status: string; code?: string } => {
  try {
    decodeFrame(bytes(hex));
    return { status: "valid" };
  } catch (error) {
    if (error instanceof Refusal) return { status: "rejected", code: error.code };
    // A prelude refusal is reported as a message rather than as a `Refusal`, because the prelude
    // decoder returns its verdict and the frame decoder is the one that has to throw.
    const prefix = "CRDT group is not canonical: ";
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
    const operations = decodeFrame(bytes(vector.expectedGroupHex)).group.operations;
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

const ownerOf = (operation: Operation): string =>
  (operation["owner"] as { readonly operationId: string }).operationId;

describe("the container owner a frame does not carry", () => {
  for (const vector of corpus.semanticCases) {
    it(vector.name, () => {
      const decoded = decodeFrame(bytes(vector.fullHex));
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
