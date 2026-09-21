import { readFileSync } from "node:fs";

import { convexToJson } from "convex/values";
import { describe, expect, test } from "vitest";

import type { Group, MergeScalar, Operation, Scenario } from "../../../src/merge/model.js";
import { Materialized, type ObservationTable } from "../../../src/merge/materialize.js";
import { State } from "../../../src/merge/state.js";
import { Refusal } from "../../../src/merge/refusal";
import { NativeStore } from "../../../src/storage/native";
import { Store } from "../../../src/storage/store";
import { FakeBinding } from "../../testkit/fake/binding";
import { fields } from "../../testkit/value";

const reference = (id: string, kind: "text" | "count" | "map" = "text"): MergeScalar => ({
  type: "container",
  containerId: id,
  kind,
});

const codeOf = (run: () => unknown): string => {
  try {
    run();
  } catch (error) {
    if (error instanceof Refusal) return error.code;
    throw error;
  }
  return "";
};

describe("observation projection", () => {
  test("resolves a reference from the observation of the container it names", () => {
    const table: ObservationTable = {
      "": {
        kind: "map",
        entries: [
          { key: "body", value: reference("a:1:0") },
          { key: "meta", value: reference("a:1:1", "map") },
        ],
      },
      "a:1:0": { kind: "text", text: "hello", scalars: [], marks: [] },
      "a:1:1": {
        kind: "map",
        entries: [
          {
            key: "tags",
            value: {
              type: "array",
              items: [{ type: "string", value: "x" }, reference("a:1:2", "count")],
            },
          },
        ],
      },
      "a:1:2": { kind: "count", value: "7" },
    };
    expect(new Materialized(table).project("")).toEqual({
      body: "hello",
      meta: { tags: ["x", 7] },
    });
  });

  test("reads a register through the same walk, and an unassigned one as null", () => {
    const table: ObservationTable = {
      "": { kind: "register", assigned: true, value: reference("a:1:0") },
      "a:1:0": { kind: "register", assigned: false },
    };
    expect(new Materialized(table).project("")).toBeNull();
  });

  test("refuses a reference to a container the table does not hold", () => {
    const table: ObservationTable = {
      "": { kind: "map", entries: [{ key: "b", value: reference("gone") }] },
    };
    expect(codeOf(() => new Materialized(table).project(""))).toBe("unknownReference");
  });

  test("refuses a cycle rather than walking it to the depth bound", () => {
    const table: ObservationTable = {
      "": { kind: "map", entries: [{ key: "a", value: reference("a:1:0", "map") }] },
      "a:1:0": { kind: "map", entries: [{ key: "back", value: reference("", "map") }] },
    };
    expect(codeOf(() => new Materialized(table).project(""))).toBe("ownershipCycle");
  });

  test("refuses nesting past the owner-path bound of sixty-four", () => {
    const id = (level: number) => `a:1:${level}`;
    const table: Record<string, ObservationTable[string]> = {
      "": { kind: "map", entries: [{ key: "next", value: reference(id(0), "map") }] },
    };
    for (let level = 0; level < 70; level += 1) {
      table[id(level)] = {
        kind: "map",
        entries: [{ key: "next", value: reference(id(level + 1), "map") }],
      };
    }
    table[id(70)] = { kind: "count", value: "1" };
    expect(codeOf(() => new Materialized(table).project(""))).toBe("limitExceeded");
  });
});

test("the storage adapter decodes projected document float tags", async () => {
  const binding = new FakeBinding({
    merge: () => ({
      valueRead: async () =>
        JSON.stringify({
          nan: { $float: "AAAAAAAA+H8=" },
          negativeInfinity: { $float: "AAAAAAAA8P8=" },
          negativeZero: { $float: "AAAAAAAAAIA=" },
          positiveInfinity: { $float: "AAAAAAAA8H8=" },
        }),
    }),
  });
  const at = { table: "notes", rowId: "note-1", field: "body" };
  const read = await new Store(new NativeStore(binding)).merge.value.read(at);
  const value = fields(read);
  expect(Number.isNaN(value.nan)).toBe(true);
  expect(value.negativeInfinity).toBe(-Infinity);
  expect(Object.is(value.negativeZero, -0)).toBe(true);
  expect(value.positiveInfinity).toBe(Infinity);
});

const protocol = new URL("../../../../../protocol/merge/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8"));
const manifest = readJson("manifest.json") as { projection: { path: string }[] };

type ProjectionCase =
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
      };
    };

const treeScenario = (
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

const treeSummary = (
  value: unknown,
): { depth: number; rootId?: string; leafId?: string; leafValue?: unknown } => {
  if (!Array.isArray(value) || value.length !== 1) return { depth: 0 };
  let node = value[0] as { id?: string; value?: unknown; children?: unknown[] };
  const rootId = node.id;
  let depth = 1;
  while (Array.isArray(node.children) && node.children.length === 1) {
    node = node.children[0] as typeof node;
    depth += 1;
  }
  return { depth, rootId, leafId: node.id, leafValue: node.value };
};

const applicationJson = (value: unknown): unknown => {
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

describe("projection corpus", () => {
  for (const { path } of manifest.projection) {
    const corpus = readJson(path) as { cases: ProjectionCase[] };
    for (const projection of corpus.cases) {
      test(projection.name, () => {
        if (projection.type === "generatedTree") {
          const scenario = treeScenario(projection.depth, projection.operationsPerGroup);
          const materialized = new State(scenario).materialize(scenario.deliveries[0]!);
          expect(treeSummary(materialized.project("generated"))).toEqual({
            depth: projection.depth,
            ...projection.expected,
          });
          return;
        }
        const scenario = readJson(projection.scenario) as Scenario & {
          readonly deliveries: readonly string[][];
        };
        expect(scenario.containers).toHaveLength(1);
        expect(scenario.containers[0]!.id).toBe(projection.containerId);
        for (const delivery of scenario.deliveries) {
          const projected = new State(scenario)
            .materialize(delivery)
            .project(projection.containerId);
          for (const key of projection.ownKeys ?? []) {
            expect(Object.getPrototypeOf(projected)).toBe(Object.prototype);
            expect(Object.hasOwn(projected as object, key)).toBe(true);
          }
          const comparable =
            projection.encoding === "convexJson" ? applicationJson(projected) : projected;
          expect(comparable, `${projection.scenario} ${delivery.join(",")}`).toEqual(
            projection.expected,
          );
        }
      });
    }
  }
});
