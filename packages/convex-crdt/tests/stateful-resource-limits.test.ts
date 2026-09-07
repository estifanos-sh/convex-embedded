import { describe, expect, it } from "vitest";

import type { Container, Group, Operation, TransitionScenario } from "../src/conformance.js";
import { encodeGroup } from "./support/reference-codec.js";
import { numberMaximum } from "./support/limits.js";
import { ReferenceSubject } from "./support/subject.js";

function scenario(containers: Container[]): TransitionScenario {
  return {
    format: "convex-crdt-transition/v1",
    laws: ["limits.atomic-rejection"],
    name: "test-only resource delivery",
    epoch: "1",
    containers,
    attempts: [],
    steps: [],
  };
}

function group(
  actorId: string,
  counter: string,
  dependencyGroupIds: string[],
  operations: Operation[],
): Group {
  return {
    id: `${actorId}:${counter}`,
    actorId,
    counter,
    epoch: "1",
    dependencyGroupIds,
    operations,
  };
}

function countGroup(actorId: string, dependencyGroupIds: string[]): Group {
  return group(actorId, "1", dependencyGroupIds, [
    { type: "countAdd", id: `${actorId}:1:0`, containerId: "count", delta: "1" },
  ]);
}

function treeChain(
  actorId: string,
  counter: string,
  length: number,
  parentNodeId: string | null,
): Group {
  return group(
    actorId,
    counter,
    counter === "1" ? [] : [`${actorId}:${BigInt(counter) - 1n}`],
    Array.from({ length }, (_, index) => {
      const id = `${actorId}:${counter}:${index}`;
      const operation: Operation = {
        type: "treeInsert",
        id,
        containerId: "tree",
        nodeId: id,
        parentNodeId: index === 0 ? parentNodeId : `${actorId}:${counter}:${index - 1}`,
        afterPositionId: null,
        value: { type: "null" },
      };
      return operation;
    }),
  );
}

function deepest(nodes: unknown, depth = 0): number {
  if (!Array.isArray(nodes) || nodes.length === 0) return depth;
  const nodeId = nodes[0] as { children: unknown };
  return deepest(nodeId.children, depth + 1);
}

describe("stateful resource rejection", () => {
  it("returns a closed limitExceeded outcome for hostile raw and decoded groups", () => {
    const subject = new ReferenceSubject(scenario([{ id: "count", kind: "count" }]));
    const raw = new Uint8Array(numberMaximum("rawGroupBytes") + 1);
    expect(subject.deliver(raw)).toEqual({ status: "rejected", code: "limitExceeded" });
    expect(subject.observe()).toEqual({ count: { kind: "count", value: "0" } });

    const operations = Array.from(
      { length: numberMaximum("operationsPerGroup") + 1 },
      (_, index): Operation => ({
        type: "countAdd",
        id: `many:1:${index}`,
        containerId: "count",
        delta: "1",
      }),
    );
    const decoded = encodeGroup(group("many", "1", [], operations));
    expect(subject.deliver(decoded)).toEqual({ status: "rejected", code: "limitExceeded" });
    expect(subject.observe()).toEqual({ count: { kind: "count", value: "0" } });
  });

  it("rejects pending entry 4,097 durably without disturbing the exact-boundary set", () => {
    const subject = new ReferenceSubject(scenario([{ id: "count", kind: "count" }]));
    const maximum = numberMaximum("pendingGroupsPerField");
    for (let index = 0; index < maximum; index += 1) {
      const pending = countGroup(`p${index}`, ["root:1"]);
      expect(subject.deliver(encodeGroup(pending))).toEqual({ status: "pending" });
    }
    const over = countGroup("over", ["root:1"]);
    const overBytes = encodeGroup(over);
    expect(subject.deliver(overBytes)).toEqual({ status: "rejected", code: "limitExceeded" });
    expect(subject.deliver(overBytes)).toEqual({
      status: "duplicate",
      settlement: "rejected",
      code: "limitExceeded",
    });

    const root = countGroup("root", []);
    const outcome = subject.deliver(encodeGroup(root));
    expect(outcome.status).toBe("applied");
    if (outcome.status !== "applied") throw new Error("root did not apply");
    expect(outcome.activated).toHaveLength(maximum);
    expect(outcome.activated).not.toContain("over:1");
    expect(subject.observe()).toEqual({
      count: { kind: "count", value: (maximum + 1).toString() },
    });
  });

  it("rejects tree cycle-work one over without publishing the new nodeId", () => {
    const subject = new ReferenceSubject(scenario([{ id: "tree", kind: "tree" }]));
    // A 90-nodeId chain requires 1 + ... + 90 = 4,095 selected-parentNodeId inspections.
    const exact = treeChain("tree", "1", 90, null);
    expect(subject.deliver(encodeGroup(exact))).toEqual({ status: "applied", activated: [] });
    expect(deepest((subject.observe().tree as { roots: unknown }).roots)).toBe(90);

    // Resolving the same chain plus one nodeId requires 4,186 inspections and must roll back.
    const over = treeChain("tree", "2", 1, "tree:1:89");
    const bytes = encodeGroup(over);
    expect(subject.deliver(bytes)).toEqual({ status: "rejected", code: "limitExceeded" });
    expect(subject.deliver(bytes)).toEqual({
      status: "duplicate",
      settlement: "rejected",
      code: "limitExceeded",
    });
    expect(deepest((subject.observe().tree as { roots: unknown }).roots)).toBe(90);
  });
});
