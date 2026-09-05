import { readFileSync } from "node:fs";

import fc from "fast-check";
import { describe, expect, it } from "vitest";

import {
  parseManifest,
  parseScenario,
  parseTransitionScenario,
  type CanonicalValue,
  type Operation,
  type Scenario,
} from "../src/conformance.js";
import {
  MAINTENANCE_TRANSITION_FORMAT_V1,
  parseMaintenanceScenario,
} from "./support/maintenance.js";
import { evaluateReference } from "./support/reference.js";
import { ReferenceSubject, type ConformanceSubject } from "./support/subject.js";
import { deliverAttempt } from "./support/transition.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as unknown;
const manifest = parseManifest(readJson("manifest.json"));

describe("language-neutral semantic cases", () => {
  for (const { path } of manifest.cases) {
    it(path, () => {
      const scenario = parseScenario(readJson(path));
      expect(manifest.laws).toContain(scenario.law);
      for (const delivery of scenario.deliveries) {
        expect(evaluateReference(scenario, delivery)).toEqual(scenario.expected);
      }
      for (const prefix of scenario.prefixes) {
        expect(evaluateReference(scenario, prefix.delivery)).toEqual(prefix.expected);
      }
    });
  }
});

describe("stateful delivery cases", () => {
  for (const { path } of manifest.transitions) {
    it(path, () => {
      const scenario = parseTransitionScenario(readJson(path));
      let subject: ConformanceSubject = new ReferenceSubject(scenario);
      for (const step of scenario.steps) {
        if (step.type === "deliver") {
          expect(deliverAttempt(subject, scenario, step.attempt)).toEqual(step.expected);
        } else if (step.type === "observe") expect(subject.observe()).toEqual(step.expected);
        else subject = subject.reopen();
      }
    });
  }
});

it("every registered law has an executable case", () => {
  const covered = new Set<string>();
  for (const { path } of manifest.cases) covered.add(parseScenario(readJson(path)).law);
  for (const { path } of manifest.transitions) {
    for (const law of parseTransitionScenario(readJson(path)).laws) covered.add(law);
  }
  for (const { path } of manifest.maintenance) {
    const value = readJson(path);
    if (
      value !== null &&
      typeof value === "object" &&
      "format" in value &&
      value.format === MAINTENANCE_TRANSITION_FORMAT_V1
    ) {
      for (const law of parseMaintenanceScenario(value).laws) covered.add(law);
    }
  }
  expect([...manifest.laws].filter((law) => !covered.has(law))).toEqual([]);
});

it("the shared corpus executes every operation and canonical-value variant", () => {
  const operationTypes = new Set<Operation["type"]>();
  const valueTypes = new Set<CanonicalValue["type"]>();
  const visitValue = (value: CanonicalValue): void => {
    valueTypes.add(value.type);
    if (value.type === "array") for (const item of value.items) visitValue(item);
    if (value.type === "object") for (const entry of value.entries) visitValue(entry.value);
  };
  const visitOperation = (operation: Operation): void => {
    operationTypes.add(operation.type);
    if ("value" in operation) visitValue(operation.value);
  };
  for (const { path } of manifest.cases) {
    for (const group of parseScenario(readJson(path)).groups) {
      for (const operation of group.operations) visitOperation(operation);
    }
  }
  for (const { path } of manifest.transitions) {
    for (const { group } of parseTransitionScenario(readJson(path)).attempts) {
      for (const operation of group.operations) visitOperation(operation);
    }
  }
  expect([...operationTypes].sort()).toEqual(
    [
      "containerCreate",
      "countAdd",
      "groupVisibilityAssign",
      "mapAssign",
      "mapRetract",
      "sequenceInsert",
      "sequenceMove",
      "sequenceRetract",
      "setAdd",
      "setRetract",
      "textInsert",
      "textMarkAssign",
      "textMarkRetract",
      "textRetract",
      "treeInsert",
      "treeMove",
      "treeRetract",
      "registerAssign",
    ].sort(),
  );
  expect([...valueTypes].sort()).toEqual(
    [
      "array",
      "boolean",
      "bytes",
      "container",
      "float",
      "integer",
      "null",
      "object",
      "string",
    ].sort(),
  );
});

describe("protocol rejection", () => {
  const valid = (): Record<string, unknown> =>
    structuredClone(readJson("cases/register/concurrent.json")) as Record<string, unknown>;

  it.each([
    ["zero", []],
    [
      "two",
      [
        { id: "status", kind: "register" },
        { id: "other", kind: "count" },
      ],
    ],
  ])("rejects %s schema roots", (_name, containers) => {
    const scenario = valid();
    scenario.containers = containers;
    expect(() => parseScenario(scenario)).toThrow(/must contain exactly one root/);
  });

  it.each([
    ["zero", []],
    [
      "two",
      [
        { id: "status", kind: "register" },
        { id: "other", kind: "count" },
      ],
    ],
  ])("rejects transitions with %s schema roots", (_name, containers) => {
    const transition = structuredClone(readJson("transitions/delivery.json")) as Record<
      string,
      unknown
    >;
    transition.containers = containers;
    expect(() => parseTransitionScenario(transition)).toThrow(/must contain exactly one root/);
  });

  it("rejects an operation id that can be re-authored under another group", () => {
    const scenario = valid();
    const groups = scenario.groups as { operations: { id: string }[] }[];
    groups[1]!.operations[0]!.id = "bob:2:0";
    expect(() => parseScenario(scenario)).toThrow(/does not match its group and ordinal/);
  });

  it("rejects a control that targets another actorId's group", () => {
    const scenario = valid();
    const groups = scenario.groups as Record<string, unknown>[];
    groups.push({
      id: "bob:2",
      actorId: "bob",
      counter: "2",
      epoch: "1",
      dependencyGroupIds: ["alice:1", "bob:1"],
      operations: [
        { type: "groupVisibilityAssign", id: "bob:2:0", groupId: "alice:1", visible: false },
      ],
    });
    (scenario.deliveries as string[][]).forEach((delivery) => delivery.push("bob:2"));
    expect(() => parseScenario(scenario)).toThrow(/crosses actorId sessions/);
  });

  it("rejects noncanonical NaNs", () => {
    const scenario = valid();
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[0]!.operations[0]!.value = { type: "float", bits: "7ff0000000000001" };
    expect(() => parseScenario(scenario)).toThrow(/canonical NaN/);
  });

  it("rejects stale dependencyGroupIds instead of silently dropping them", () => {
    const scenario = valid();
    const groups = scenario.groups as Record<string, unknown>[];
    groups[0]!.dependencyGroupIds = ["missing:1"];
    expect(() => parseScenario(scenario)).toThrow(/unknown dependency/);
  });

  it("rejects legacy explicit set retraction coverage", () => {
    const scenario = structuredClone(readJson("cases/set/add-wins.json")) as Record<
      string,
      unknown
    >;
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[1]!.operations[0]!.observed = ["alice:1:0"];
    expect(() => parseScenario(scenario)).toThrow(/observed is not allowed/);
  });

  it("rejects legacy explicit map retraction coverage", () => {
    const scenario = structuredClone(readJson("cases/map/add-wins.json")) as Record<
      string,
      unknown
    >;
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[1]!.operations[0]!.observed = ["alice:1:0"];
    expect(() => parseScenario(scenario)).toThrow(/observed is not allowed/);
  });

  it("rejects a text scalar offset outside its insertion", () => {
    const scenario = structuredClone(readJson("cases/text/unicode.json")) as Record<
      string,
      unknown
    >;
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[1]!.operations[0]!.scalarIds = ["alice:1:0/3"];
    expect(() => parseScenario(scenario)).toThrow(/offset is out of range/);
  });

  it("rejects a future placement anchor", () => {
    const scenario = structuredClone(readJson("cases/sequence/occupied-gap.json")) as Record<
      string,
      unknown
    >;
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[0]!.operations[0]!.afterPositionId = "alice:2:0";
    expect(() => parseScenario(scenario)).toThrow(/noncausal sequence placement/);
  });

  it("rejects an unpaired surrogate before UTF-8 ordering", () => {
    const scenario = valid();
    const groups = scenario.groups as Record<string, unknown>[];
    groups[0]!.actorId = "\ud800";
    expect(() => parseScenario(scenario)).toThrow(/unpaired surrogate/);
  });

  it("rejects noncanonical base64", () => {
    const scenario = valid();
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[0]!.operations[0]!.value = { type: "bytes", base64: "Zg" };
    expect(() => parseScenario(scenario)).toThrow(/canonical padded base64/);
  });

  it("rejects a dynamic containerId without its exact owner reference", () => {
    const scenario = structuredClone(readJson("cases/container/composition.json")) as Record<
      string,
      unknown
    >;
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[0]!.operations[0]!.owner = {
      operationId: "alice:1:1",
      path: [{ key: "missing" }],
    };
    expect(() => parseScenario(scenario)).toThrow(/owner path/);
  });

  it("rejects a second publication of one owned containerId", () => {
    const scenario = structuredClone(readJson("cases/container/composition.json")) as Record<
      string,
      unknown
    >;
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    const value = groups[0]!.operations[1]!.value as {
      entries: { key: string; value: unknown }[];
    };
    value.entries.push({
      key: "titleCopy",
      value: { type: "container", containerId: "alice:1:0", kind: "text" },
    });
    expect(() => parseScenario(scenario)).toThrow(/exactly one matching owner reference/);
  });

  it("rejects an owned-containerId reference without its create operation", () => {
    // Built rather than carved out of a composition fixture: removing a create from one leaves
    // every other reference to it pointing at whatever renumbering moved into its id, which is a
    // wrong-kind reference and no longer the absent one this case is about.
    const scenario = {
      format: "convex-crdt-scenario/v1",
      law: "container.composition",
      name: "owned reference without its create",
      epoch: "1",
      containers: [{ id: "page", kind: "map" }],
      groups: [
        {
          id: "alice:1",
          actorId: "alice",
          counter: "1",
          epoch: "1",
          dependencyGroupIds: [],
          operations: [
            {
              type: "mapAssign",
              id: "alice:1:0",
              containerId: "page",
              key: "body",
              value: { type: "container", containerId: "ghost:1:0", kind: "text" },
            },
          ],
        },
      ],
      deliveries: [["alice:1"]],
      expected: {},
    };
    expect(() => parseScenario(scenario)).toThrow(/names no operation to own a container/);
  });

  it("rejects a root containerId id that aliases an operation id", () => {
    const scenario = valid();
    scenario.containers = [{ id: "alice:1:0", kind: "register" }];
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[0]!.operations[0]!.containerId = "alice:1:0";
    expect(() => parseScenario(scenario)).toThrow(/aliases an operation id/);
  });

  it("rejects an edit authored after its dynamic containerId became dormant", () => {
    const scenario = structuredClone(readJson("cases/container/replacement.json")) as Record<
      string,
      unknown
    >;
    const groups = scenario.groups as Record<string, unknown>[];
    groups.push({
      id: "charlie:1",
      actorId: "charlie",
      counter: "1",
      epoch: "1",
      dependencyGroupIds: ["alice:2"],
      operations: [
        {
          type: "textInsert",
          id: "charlie:1:0",
          containerId: "alice:1:0",
          afterScalarId: "alice:1:2/0",
          text: "?",
        },
      ],
    });
    expect(() => parseScenario(scenario)).toThrow(/not live in its author view/);
  });

  it("rejects a dynamic ownership cycle", () => {
    const scenario: Record<string, unknown> = {
      format: "convex-crdt-scenario/v1",
      law: "container.composition",
      name: "invalid ownership cycle",
      epoch: "1",
      containers: [{ id: "root", kind: "count" }],
      groups: [
        {
          id: "alice:1",
          actorId: "alice",
          counter: "1",
          epoch: "1",
          dependencyGroupIds: [],
          operations: [
            {
              type: "containerCreate",
              id: "alice:1:0",
              kind: "map",
              owner: { operationId: "alice:1:3", path: [] },
            },
            {
              type: "containerCreate",
              id: "alice:1:1",
              kind: "map",
              owner: { operationId: "alice:1:2", path: [] },
            },
            {
              type: "mapAssign",
              id: "alice:1:2",
              containerId: "alice:1:0",
              key: "child",
              value: { type: "container", containerId: "alice:1:1", kind: "map" },
            },
            {
              type: "mapAssign",
              id: "alice:1:3",
              containerId: "alice:1:1",
              key: "child",
              value: { type: "container", containerId: "alice:1:0", kind: "map" },
            },
          ],
        },
      ],
      deliveries: [],
      expected: {},
    };
    expect(() => parseScenario(scenario)).toThrow(/ownership cycle/);
  });

  it("rejects a causally known tree cycle while accepting the atomic rotation fixture", () => {
    const validRotation = readJson("cases/tree/atomic-rotation.json");
    expect(() => parseScenario(validRotation)).not.toThrow();
    const scenario = structuredClone(validRotation) as Record<string, unknown>;
    const groups = scenario.groups as { operations: Record<string, unknown>[] }[];
    groups[1]!.operations.pop();
    expect(() => parseScenario(scenario)).toThrow(/causally known tree cycle/);
  });

  it("rejects parallel groups from one actorId while preserving permanent counter gaps", () => {
    const validGap = readJson("cases/group/counter-chain.json");
    expect(() => parseScenario(validGap)).not.toThrow();
    const scenario = structuredClone(validGap) as Record<string, unknown>;
    const groups = scenario.groups as Record<string, unknown>[];
    groups[1]!.dependencyGroupIds = [];
    expect(() => parseScenario(scenario)).toThrow(
      /does not causally chain its actorId predecessor/,
    );
  });

  it("accepts concurrent descendant escape but rejects the same move after observing retraction", () => {
    const validEscape = readJson("cases/tree/retract-descendant.json");
    expect(() => parseScenario(validEscape)).not.toThrow();
    const scenario = structuredClone(validEscape) as Record<string, unknown>;
    const groups = scenario.groups as Record<string, unknown>[];
    groups.push({
      id: "charlie:1",
      actorId: "charlie",
      counter: "1",
      epoch: "1",
      dependencyGroupIds: ["alice:1"],
      operations: [
        {
          type: "treeMove",
          id: "charlie:1:0",
          containerId: "outline",
          nodeId: "seed:1:2",
          parentNodeId: null,
          afterPositionId: null,
        },
      ],
    });
    expect(() => parseScenario(scenario)).toThrow(/not live in its author view/);
  });
});

describe("generated delivery schedules", () => {
  it("exact count addition is permutation and duplicate invariant", () => {
    fc.assert(
      fc.property(
        fc.uniqueArray(fc.bigInt({ min: -(1n << 100n), max: 1n << 100n }), {
          minLength: 1,
          maxLength: 12,
        }),
        fc.array(fc.nat(), { maxLength: 24 }),
        (deltas, duplicateIndexes) => {
          const groups = deltas.map((delta, index) => ({
            id: `actorId${index}:${index + 1}`,
            actorId: `actorId${index}`,
            counter: `${index + 1}`,
            epoch: "1",
            dependencyGroupIds: [],
            operations: [
              {
                type: "countAdd" as const,
                id: `actorId${index}:${index + 1}:0`,
                containerId: "count",
                delta: delta.toString(),
              },
            ],
          }));
          const base = groups.map(({ id }) => id);
          const delivery = [
            ...base.toReversed(),
            ...duplicateIndexes.map((index) => base[index % base.length]!),
          ];
          const scenario: Scenario = {
            format: "convex-crdt-scenario/v1",
            law: "count.exact",
            name: "generated exact count",
            epoch: "1",
            containers: [{ id: "count", kind: "count" }],
            groups,
            deliveries: [delivery],
            prefixes: [],
            expected: {},
          };
          const expected = deltas.reduce((sum, delta) => sum + delta, 0n).toString();
          expect(evaluateReference(scenario, delivery)).toEqual({
            count: { kind: "count", value: expected },
          });
        },
      ),
      { numRuns: 512, seed: 0x0c0ffee },
    );
  });
});
