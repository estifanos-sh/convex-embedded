import { readFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";

import { describe, expect, it } from "vitest";

import {
  parseScenario,
  parseTransitionScenario,
  type DeliveryOutcome,
  type Scenario,
  type TransitionScenario,
} from "../src/conformance.js";
import { decodeGroup, encodeGroup } from "./support/reference-codec.js";
import { evaluateReference } from "./support/reference.js";
import { ReferenceSubject, type ConformanceSubject } from "./support/subject.js";
import { deliverAttempt } from "./support/transition.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as unknown;

type Mismatch = {
  step: number;
  expected: unknown;
  actual: unknown;
};

type ScenarioMismatch = {
  delivery: number | `prefix:${number}`;
  expected: Record<string, unknown>;
  actual: Record<string, unknown>;
};

type ScenarioEvaluator = (
  scenario: Scenario,
  delivery: readonly string[],
) => Record<string, unknown>;

function firstMismatch(
  scenario: TransitionScenario,
  initialSubject: ConformanceSubject,
): Mismatch | null {
  let subject = initialSubject;
  for (const [index, step] of scenario.steps.entries()) {
    if (step.type === "reopen") {
      subject = subject.reopen();
      continue;
    }
    const actual =
      step.type === "deliver" ? deliverAttempt(subject, scenario, step.attempt) : subject.observe();
    if (!isDeepStrictEqual(actual, step.expected)) {
      return { step: index, expected: step.expected, actual };
    }
  }
  return null;
}

function expectKilledBy(
  law: string,
  scenario: TransitionScenario,
  subject: ConformanceSubject,
  mismatch: Mismatch,
): void {
  expect(scenario.laws, `${law} must be named by the witness`).toContain(law);
  expect(firstMismatch(scenario, subject), `${law} did not kill its mutant`).toEqual(mismatch);
}

function firstScenarioMismatch(
  scenario: Scenario,
  evaluate: ScenarioEvaluator,
): ScenarioMismatch | null {
  for (const [index, delivery] of scenario.deliveries.entries()) {
    const actual = evaluate(scenario, delivery);
    if (!isDeepStrictEqual(actual, scenario.expected)) {
      return { delivery: index, expected: scenario.expected, actual };
    }
  }
  for (const [index, prefix] of scenario.prefixes.entries()) {
    const actual = evaluate(scenario, prefix.delivery);
    if (!isDeepStrictEqual(actual, prefix.expected)) {
      return { delivery: `prefix:${index}`, expected: prefix.expected, actual };
    }
  }
  return null;
}

function expectScenarioKilledBy(
  law: string,
  scenario: Scenario,
  evaluate: ScenarioEvaluator,
  mismatch: ScenarioMismatch,
): void {
  expect(scenario.law, `${law} must be named by the witness`).toBe(law);
  expect(firstScenarioMismatch(scenario, evaluate), `${law} did not kill its mutant`).toEqual(
    mismatch,
  );
}

function atomicTransition(deliverTwice: boolean): TransitionScenario {
  const fixture = parseScenario(readJson("cases/group/atomic.json"));
  const setup = fixture.groups.find(({ id }) => id === "setup:1");
  const atomic = fixture.groups.find(({ id }) => id === "alice:1");
  if (setup === undefined || atomic === undefined)
    throw new Error("atomic fixture groups are missing");
  const steps: TransitionScenario["steps"] = [
    {
      type: "deliver",
      attempt: "setup",
      expected: { status: "applied", activated: [] },
    },
    {
      type: "deliver",
      attempt: "atomic",
      expected: { status: "applied", activated: [] },
    },
  ];
  if (deliverTwice) {
    steps.push({
      type: "deliver",
      attempt: "atomic",
      expected: { status: "duplicate", settlement: "applied" },
    });
  }
  steps.push({ type: "observe", expected: fixture.expected });
  return {
    format: "convex-crdt-transition/v1",
    laws: [fixture.law, ...(deliverTwice ? ["group.idempotent"] : [])],
    name: `${fixture.name} mutant witness`,
    epoch: fixture.epoch,
    containers: fixture.containers,
    attempts: [
      { id: "setup", group: setup },
      { id: "atomic", group: atomic },
    ],
    steps,
  };
}

class PartialGroupApplyMutant implements ConformanceSubject {
  private constructor(
    private readonly inner: ConformanceSubject,
    private readonly targetGroupId: string,
  ) {}

  static create(scenario: TransitionScenario, targetGroupId: string): PartialGroupApplyMutant {
    return new PartialGroupApplyMutant(new ReferenceSubject(scenario), targetGroupId);
  }

  deliver(bytes: Uint8Array): DeliveryOutcome {
    const group = decodeGroup(bytes);
    if (group.id === this.targetGroupId) group.operations = group.operations.slice(0, 1);
    return this.inner.deliver(encodeGroup(group));
  }

  observe(): Record<string, unknown> {
    return this.inner.observe();
  }

  reopen(): ConformanceSubject {
    return new PartialGroupApplyMutant(this.inner.reopen(), this.targetGroupId);
  }
}

class DuplicateApplicationMutant implements ConformanceSubject {
  readonly #extraCountByContainer: Map<string, bigint>;

  private constructor(
    private readonly inner: ConformanceSubject,
    extraCountByContainer = new Map<string, bigint>(),
  ) {
    this.#extraCountByContainer = extraCountByContainer;
  }

  static create(scenario: TransitionScenario): DuplicateApplicationMutant {
    return new DuplicateApplicationMutant(new ReferenceSubject(scenario));
  }

  deliver(bytes: Uint8Array): DeliveryOutcome {
    const outcome = this.inner.deliver(bytes);
    if (outcome.status !== "duplicate" || outcome.settlement !== "applied") return outcome;
    const group = decodeGroup(bytes);
    for (const operation of group.operations) {
      if (operation.type !== "countAdd") continue;
      const previous = this.#extraCountByContainer.get(operation.containerId) ?? 0n;
      this.#extraCountByContainer.set(operation.containerId, previous + BigInt(operation.delta));
    }
    return outcome;
  }

  observe(): Record<string, unknown> {
    const observation = structuredClone(this.inner.observe());
    for (const [containerId, extra] of this.#extraCountByContainer) {
      const value = observation[containerId] as { kind?: unknown; value?: unknown } | undefined;
      if (value?.kind !== "count" || typeof value.value !== "string") {
        throw new Error(`duplicate count groupId ${containerId} is not observable`);
      }
      value.value = (BigInt(value.value) + extra).toString();
    }
    return observation;
  }

  reopen(): ConformanceSubject {
    return new DuplicateApplicationMutant(
      this.inner.reopen(),
      new Map(this.#extraCountByContainer),
    );
  }
}

class SilentStaleEpochMutant implements ConformanceSubject {
  private constructor(
    private readonly epoch: string,
    private readonly inner: ConformanceSubject,
  ) {}

  static create(scenario: TransitionScenario): SilentStaleEpochMutant {
    return new SilentStaleEpochMutant(scenario.epoch, new ReferenceSubject(scenario));
  }

  deliver(bytes: Uint8Array): DeliveryOutcome {
    const group = decodeGroup(bytes);
    if (group.epoch !== this.epoch) return { status: "applied", activated: [] };
    return this.inner.deliver(bytes);
  }

  observe(): Record<string, unknown> {
    return this.inner.observe();
  }

  reopen(): ConformanceSubject {
    return new SilentStaleEpochMutant(this.epoch, this.inner.reopen());
  }
}

// Orders register candidates by OperationId bytes alone, ignoring the causal height that leads the
// priority key. Every case in the corpus except height-dominates resolves the same way under both.
const idOnlyPriorityMutant: ScenarioEvaluator = (scenario, delivery) => {
  const observation = structuredClone(evaluateReference(scenario, delivery));
  const groups = new Map(scenario.groups.map((group) => [group.id, group]));
  for (const container of scenario.containers) {
    if (container.kind !== "register") continue;
    let winner:
      | Extract<Scenario["groups"][number]["operations"][number], { type: "registerAssign" }>
      | undefined;
    for (const groupId of delivery) {
      for (const operation of groups.get(groupId)?.operations ?? []) {
        if (operation.type !== "registerAssign" || operation.containerId !== container.id) continue;
        if (winner === undefined || operation.id > winner.id) winner = operation;
      }
    }
    observation[container.id] =
      winner === undefined
        ? { kind: "register", assigned: false }
        : { kind: "register", assigned: true, value: winner.value };
  }
  return observation;
};

const arrivalOrderPriorityMutant: ScenarioEvaluator = (scenario, delivery) => {
  const observation = structuredClone(evaluateReference(scenario, delivery));
  const groups = new Map(scenario.groups.map((group) => [group.id, group]));
  for (const containerId of scenario.containers) {
    if (containerId.kind !== "register") continue;
    let assigned:
      | Extract<Scenario["groups"][number]["operations"][number], { type: "registerAssign" }>
      | undefined;
    for (const groupId of delivery) {
      const group = groups.get(groupId);
      for (const operation of group?.operations ?? []) {
        if (operation.type === "registerAssign" && operation.containerId === containerId.id) {
          assigned = operation;
        }
      }
    }
    observation[containerId.id] =
      assigned === undefined
        ? { kind: "register", assigned: false }
        : { kind: "register", assigned: true, value: assigned.value };
  }
  return observation;
};

const globalRetractionMutant: ScenarioEvaluator = (scenario, delivery) => {
  const mutated = structuredClone(scenario);
  const additions = mutated.groups.flatMap((group) =>
    group.operations.flatMap((operation) =>
      operation.type === "setAdd" ? [{ group: group.id, value: operation.value }] : [],
    ),
  );
  for (const group of mutated.groups) {
    for (const operation of group.operations) {
      if (operation.type !== "setRetract") continue;
      const value = JSON.stringify(operation.value);
      group.dependencyGroupIds = [
        ...new Set([
          ...group.dependencyGroupIds,
          ...additions
            .filter((addition) => JSON.stringify(addition.value) === value)
            .map((addition) => addition.group),
        ]),
      ];
    }
  }
  return evaluateReference(mutated, delivery);
};

const allCausalRetractionMutant: ScenarioEvaluator = (scenario, delivery) =>
  evaluateReference(scenario, delivery, undefined, "allCausal");
const currentStateRetractionMutant: ScenarioEvaluator = (scenario, delivery) =>
  evaluateReference(scenario, delivery, undefined, "currentState");
const winnerOnlyRetractionMutant: ScenarioEvaluator = (scenario, delivery) =>
  evaluateReference(scenario, delivery, undefined, "winnerOnly");
const directDependencyRetractionMutant: ScenarioEvaluator = (scenario, delivery) =>
  evaluateReference(scenario, delivery, undefined, "directDependencies");
const ignoredRetractionOrdinalMutant: ScenarioEvaluator = (scenario, delivery) =>
  evaluateReference(scenario, delivery, undefined, "ignoreOrdinals");

const ignoredStablePlacementsMutant: ScenarioEvaluator = (scenario, delivery) => {
  const mutated = structuredClone(scenario);
  for (const group of mutated.groups) {
    for (const operation of group.operations) {
      if (operation.type === "sequenceInsert" || operation.type === "sequenceMove") {
        operation.afterPositionId = null;
      }
    }
  }
  return evaluateReference(mutated, delivery);
};

const ignoredTextMarksMutant: ScenarioEvaluator = (scenario, delivery) => {
  const mutated = structuredClone(scenario);
  for (const group of mutated.groups) {
    group.operations = group.operations.filter(
      (operation) => operation.type !== "textMarkAssign" && operation.type !== "textMarkRetract",
    );
  }
  return evaluateReference(mutated, delivery);
};

const utf16OffsetMutant: ScenarioEvaluator = (scenario, delivery) => {
  const delivered = new Set(delivery);
  const units: { id: string; value: string }[] = [];
  const retracted = new Set<string>();
  let containerId: string | undefined;
  for (const group of scenario.groups) {
    if (!delivered.has(group.id)) continue;
    for (const operation of group.operations) {
      if (operation.type === "textInsert") {
        containerId = operation.containerId;
        for (const [offset, value] of operation.text.split("").entries()) {
          units.push({ id: `${operation.id}/${offset}`, value });
        }
      } else if (operation.type === "textRetract") {
        containerId = operation.containerId;
        for (const item of operation.scalarIds) retracted.add(item);
      }
    }
  }
  if (containerId === undefined) return evaluateReference(scenario, delivery);
  const visible = units.filter(({ id }) => !retracted.has(id));
  return {
    [containerId]: {
      kind: "text",
      text: visible.map(({ value }) => value).join(""),
      scalars: visible.map(({ id }) => id),
      marks: [],
    },
  };
};

type ObservedTreeNode = {
  id: string;
  value: unknown;
  children: ObservedTreeNode[];
};

const treeCycleDroppingMutant: ScenarioEvaluator = (scenario, delivery) => {
  const delivered = new Set(delivery);
  const parents = new Map<string, string | null>();
  for (const group of scenario.groups) {
    if (!delivered.has(group.id)) continue;
    for (const operation of group.operations) {
      if (operation.type === "treeInsert" || operation.type === "treeMove") {
        parents.set(operation.nodeId, operation.parentNodeId);
      }
    }
  }
  const cyclic = new Set<string>();
  for (const start of parents.keys()) {
    const path: string[] = [];
    const indexes = new Map<string, number>();
    let nodeId: string | null | undefined = start;
    while (nodeId !== null && nodeId !== undefined) {
      const previous = indexes.get(nodeId);
      if (previous !== undefined) {
        for (const member of path.slice(previous)) cyclic.add(member);
        break;
      }
      indexes.set(nodeId, path.length);
      path.push(nodeId);
      nodeId = parents.get(nodeId);
    }
  }

  const observation = structuredClone(evaluateReference(scenario, delivery));
  for (const containerId of scenario.containers) {
    if (containerId.kind !== "tree") continue;
    const tree = observation[containerId.id] as { kind: "tree"; roots: ObservedTreeNode[] };
    const retain = (nodes: ObservedTreeNode[]): ObservedTreeNode[] =>
      nodes
        .filter((nodeId) => !cyclic.has(nodeId.id))
        .map((nodeId) => ({ ...nodeId, children: retain(nodeId.children) }));
    tree.roots = retain(tree.roots);
  }
  return observation;
};

const broadDependentVisibilityMutant: ScenarioEvaluator = (scenario, delivery) => {
  const delivered = new Set(delivery);
  const hidden = new Set<string>();
  for (const group of scenario.groups) {
    if (!delivered.has(group.id)) continue;
    for (const operation of group.operations) {
      if (operation.type === "groupVisibilityAssign" && !operation.visible)
        hidden.add(operation.groupId);
    }
  }
  let changed = true;
  while (changed) {
    changed = false;
    for (const group of scenario.groups) {
      if (
        delivered.has(group.id) &&
        !hidden.has(group.id) &&
        group.dependencyGroupIds.some((dependency) => hidden.has(dependency))
      ) {
        hidden.add(group.id);
        changed = true;
      }
    }
  }
  return evaluateReference(
    scenario,
    delivery.filter((group) => !hidden.has(group)),
  );
};

describe("CRDT semantic corpus mutant sensitivity", () => {
  it("group.atomic kills partial-group-apply", () => {
    const scenario = atomicTransition(false);
    expectKilledBy("group.atomic", scenario, PartialGroupApplyMutant.create(scenario, "alice:1"), {
      step: 2,
      expected: {
        field: {
          kind: "map",
          entries: [
            {
              key: "title",
              value: { type: "container", containerId: "setup:1:0", kind: "register" },
            },
            {
              key: "votes",
              value: { type: "container", containerId: "setup:1:2", kind: "count" },
            },
          ],
        },
        "setup:1:0": {
          kind: "register",
          assigned: true,
          value: { type: "string", value: "draft" },
        },
        "setup:1:2": { kind: "count", value: "1" },
      },
      actual: {
        field: {
          kind: "map",
          entries: [
            {
              key: "title",
              value: { type: "container", containerId: "setup:1:0", kind: "register" },
            },
            {
              key: "votes",
              value: { type: "container", containerId: "setup:1:2", kind: "count" },
            },
          ],
        },
        "setup:1:0": {
          kind: "register",
          assigned: true,
          value: { type: "string", value: "draft" },
        },
        "setup:1:2": { kind: "count", value: "0" },
      },
    });
  });

  it("group.idempotent kills duplicate-application", () => {
    const scenario = atomicTransition(true);
    expectKilledBy("group.idempotent", scenario, DuplicateApplicationMutant.create(scenario), {
      step: 3,
      expected: {
        field: {
          kind: "map",
          entries: [
            {
              key: "title",
              value: { type: "container", containerId: "setup:1:0", kind: "register" },
            },
            {
              key: "votes",
              value: { type: "container", containerId: "setup:1:2", kind: "count" },
            },
          ],
        },
        "setup:1:0": {
          kind: "register",
          assigned: true,
          value: { type: "string", value: "draft" },
        },
        "setup:1:2": { kind: "count", value: "1" },
      },
      actual: {
        field: {
          kind: "map",
          entries: [
            {
              key: "title",
              value: { type: "container", containerId: "setup:1:0", kind: "register" },
            },
            {
              key: "votes",
              value: { type: "container", containerId: "setup:1:2", kind: "count" },
            },
          ],
        },
        "setup:1:0": {
          kind: "register",
          assigned: true,
          value: { type: "string", value: "draft" },
        },
        "setup:1:2": { kind: "count", value: "2" },
      },
    });
  });

  it("epoch.reject-stale kills silent-stale-epoch", () => {
    const scenario = parseTransitionScenario(readJson("transitions/delivery.json"));
    expectKilledBy("epoch.reject-stale", scenario, SilentStaleEpochMutant.create(scenario), {
      step: 7,
      expected: { status: "rejected", code: "staleEpoch" },
      actual: { status: "applied", activated: [] },
    });
  });

  it("register.priority kills id-only priority", () => {
    const scenario = parseScenario(readJson("cases/register/height-dominates.json"));
    expectScenarioKilledBy("register.priority", scenario, idOnlyPriorityMutant, {
      delivery: 0,
      expected: scenario.expected,
      actual: {
        status: {
          kind: "register",
          assigned: true,
          value: { type: "string", value: "charlie" },
        },
      },
    });
  });

  it("register.priority kills arrival-order-priority", () => {
    const scenario = parseScenario(readJson("cases/register/concurrent.json"));
    expectScenarioKilledBy("register.priority", scenario, arrivalOrderPriorityMutant, {
      delivery: 1,
      expected: scenario.expected,
      actual: {
        status: {
          kind: "register",
          assigned: true,
          value: { type: "string", value: "alice" },
        },
      },
    });
  });

  it("set.observed-retraction kills global-retraction", () => {
    const scenario = parseScenario(readJson("cases/set/add-wins.json"));
    expectScenarioKilledBy("set.observed-retraction", scenario, globalRetractionMutant, {
      delivery: 0,
      expected: scenario.expected,
      actual: { tags: { kind: "set", values: [] } },
    });
  });

  it.each([
    ["all-causal", "cases/group/retraction-coverage-frozen.json", allCausalRetractionMutant],
    ["current-state", "cases/group/retraction-coverage-frozen.json", currentStateRetractionMutant],
    ["winner-only", "cases/map/retract-all-active.json", winnerOnlyRetractionMutant],
    [
      "direct-dependencyGroupIds",
      "cases/set/transitive-retraction.json",
      directDependencyRetractionMutant,
    ],
    [
      "ignored-ordinal",
      "cases/group/implicit-retraction-order.json",
      ignoredRetractionOrdinalMutant,
    ],
  ] as const)("implicit retraction kills %s coverage", (_name, path, mutant) => {
    const scenario = parseScenario(readJson(path));
    expect(firstScenarioMismatch(scenario, mutant)).not.toBeNull();
  });

  it("sequence.stable-placement kills ignored-stable-placements", () => {
    const scenario = parseScenario(readJson("cases/sequence/occupied-gap.json"));
    expectScenarioKilledBy("sequence.stable-placement", scenario, ignoredStablePlacementsMutant, {
      delivery: 0,
      expected: scenario.expected,
      actual: {
        items: {
          kind: "sequence",
          elements: [
            { id: "alice:3:0", value: { type: "string", value: "X" } },
            { id: "alice:2:0", value: { type: "string", value: "B" } },
            { id: "alice:1:0", value: { type: "string", value: "A" } },
          ],
        },
      },
    });
  });

  it("text.marks kills ignored-text-marks", () => {
    const scenario = parseScenario(readJson("cases/text/marks-affinity.json"));
    expectScenarioKilledBy("text.marks", scenario, ignoredTextMarksMutant, {
      delivery: 0,
      expected: scenario.expected,
      actual: {
        body: {
          kind: "text",
          text: "AlLBiCtTDq🙂U",
          scalars: [
            "seed:1:0/0",
            "bob:1:0/0",
            "carol:1:0/0",
            "seed:1:0/1",
            "bob:1:1/0",
            "seed:1:0/2",
            "bob:1:2/0",
            "carol:1:1/0",
            "seed:1:0/3",
            "bob:1:3/0",
            "alice:1:0/0",
            "carol:1:2/0",
          ],
          marks: [],
        },
      },
    });
  });

  it("text.marks kills collapsed fixed/expand boundaries", () => {
    const scenario = parseScenario(readJson("cases/text/marks-affinity.json"));
    expect(
      firstScenarioMismatch(scenario, (candidate, delivery) =>
        evaluateReference(candidate, delivery, undefined, undefined, "collapseFixedToExpand"),
      ),
    ).not.toBeNull();
  });

  it("text.marks kills coverage of causally-known hidden scalars", () => {
    const scenario = parseScenario(readJson("cases/text/marks-concurrent-visibility.json"));
    expect(
      firstScenarioMismatch(scenario, (candidate, delivery) =>
        evaluateReference(candidate, delivery, undefined, undefined, "coverKnownEnclosed"),
      ),
    ).not.toBeNull();
  });

  it("text.scalar-identity kills UTF-16-offsets", () => {
    const scenario = parseScenario(readJson("cases/text/unicode.json"));
    expectScenarioKilledBy("text.scalar-identity", scenario, utf16OffsetMutant, {
      delivery: 0,
      expected: scenario.expected,
      actual: {
        body: {
          kind: "text",
          text: "A\ude00é",
          scalars: ["alice:1:0/0", "alice:1:0/2", "alice:1:0/3"],
          marks: [],
        },
      },
    });
  });

  it("tree.cycle-fallback kills tree-cycle-dropping", () => {
    const scenario = parseScenario(readJson("cases/tree/cycle.json"));
    expectScenarioKilledBy("tree.cycle-fallback", scenario, treeCycleDroppingMutant, {
      delivery: 0,
      expected: scenario.expected,
      actual: { outline: { kind: "tree", roots: [] } },
    });
  });

  it("group.actor-scoped-visibility kills broad-dependent-work hiding", () => {
    const scenario = parseScenario(readJson("cases/group/actor-scoped-visibility.json"));
    expectScenarioKilledBy(
      "group.actor-scoped-visibility",
      scenario,
      broadDependentVisibilityMutant,
      {
        delivery: 0,
        expected: scenario.expected,
        actual: { count: { kind: "count", value: "0" } },
      },
    );
  });
});

describe("focused tree cycle regression", () => {
  it("resolves two disjoint concurrent cycles independently under every delivery", () => {
    const scenario = parseScenario(readJson("cases/tree/two-disjoint-cycles.json"));
    expect(scenario.law).toBe("tree.cycle-fallback");
    for (const delivery of scenario.deliveries) {
      expect(evaluateReference(scenario, delivery)).toEqual(scenario.expected);
    }
  });
});
