import { convexToJson } from "convex/values";

import type { Group, Operation, Scenario } from "../../../src/merge/model.js";

export type ProjectionCase =
  | {
      readonly type: "scenario";
      readonly name: string;
      readonly scenario: string;
      readonly containerId: string;
      readonly encoding: "plain" | "convexJson";
      readonly ownKeys?: readonly string[];
      readonly expected: unknown;
    }
  | {
      readonly type: "generatedTree";
      readonly name: string;
      readonly depth: number;
      readonly operationsPerGroup: number;
      readonly expected: {
        readonly rootId: string;
        readonly leafId: string;
        readonly leafValue: string;
        readonly renderedDepth: number;
      };
    };

export const treeScenario = (
  depth: number,
  operationsPerGroup: number,
): Scenario & {
  readonly deliveries: readonly string[][];
} => {
  const groups: Group[] = [];
  let parentNodeId: string | null = null;
  for (let offset = 0; offset < depth; offset += operationsPerGroup) {
    const counter = Math.floor(offset / operationsPerGroup) + 1;
    const groupId = `generated:${counter}`;
    const operations: Operation[] = [];
    for (let ordinal = 0; ordinal < Math.min(operationsPerGroup, depth - offset); ordinal += 1) {
      const id = `${groupId}:${ordinal}`;
      operations.push({
        type: "treeInsert",
        id,
        containerId: "generated",
        nodeId: id,
        parentNodeId,
        afterPositionId: null,
        value: { type: "string", value: String(offset + ordinal) },
      });
      parentNodeId = id;
    }
    groups.push({
      id: groupId,
      actorId: "generated",
      counter: String(counter),
      epoch: "1",
      dependencyGroupIds: counter === 1 ? [] : [`generated:${counter - 1}`],
      operations,
    });
  }
  return {
    epoch: "1",
    containers: [{ id: "generated", kind: "tree" }],
    groups,
    deliveries: [groups.map(({ id }) => id)],
  };
};

export const treeSummary = (
  value: unknown,
): { depth: number; rootId?: string; leafId?: string; leafValue?: unknown } => {
  if (!Array.isArray(value) || value.length !== 1) return { depth: 0 };
  let node = value[0] as { id?: string; value?: unknown; children?: unknown[] };
  const rootId = node.id;
  let depth = 1;
  while (Array.isArray(node.children) && node.children.length === 1) {
    const child: unknown = node.children[0];
    if (child === null || typeof child !== "object") break;
    node = child as typeof node;
    depth += 1;
  }
  return { depth, rootId, leafId: node.id, leafValue: node.value };
};

/** A projected value as application Convex JSON, every key an own property. */
export const applicationJson = (value: unknown): unknown => {
  if (Array.isArray(value)) return value.map(applicationJson);
  if (value !== null && typeof value === "object") {
    const result: Record<string, unknown> = {};
    for (const [key, child] of Object.entries(value)) {
      Object.defineProperty(result, key, {
        value: applicationJson(child),
        enumerable: true,
        configurable: true,
        writable: true,
      });
    }
    return result;
  }
  return convexToJson(value as never);
};
