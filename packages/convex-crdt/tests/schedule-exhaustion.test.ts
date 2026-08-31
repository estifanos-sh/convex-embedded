import { mkdirSync, readFileSync, writeFileSync } from "node:fs";
import { isDeepStrictEqual } from "node:util";

import { describe, expect, it } from "vitest";

import {
  parseManifest,
  parseScenario,
  type Operation,
  type Scenario,
  type TransitionScenario,
} from "../src/conformance.js";
import {
  GENERATED_HISTORY_SEED,
  generatedHistories,
  MAX_GENERATED_GROUPS,
  MAX_GENERATED_SCHEDULE_EVENTS,
  MAX_GENERATED_SCHEDULE_EXECUTIONS,
  MAX_TOPOLOGICAL_DELIVERIES,
} from "./support/generated-histories.js";
import {
  DependencySettlementLedger,
  minimizeOptionalEvents,
  scheduleEvents,
  topologicalDeliveries,
  type ScheduleEvent,
} from "./support/schedules.js";
import { ReferenceSubject, type ConformanceSubject } from "./support/subject.js";
import { deliverAttempt } from "./support/transition.js";

const protocol = new URL("../../../protocol/crdt/v1/", import.meta.url);
const readJson = (path: string): unknown =>
  JSON.parse(readFileSync(new URL(path, protocol), "utf8")) as unknown;
const manifest = parseManifest(readJson("manifest.json"));

function transitionFor(scenario: Scenario): TransitionScenario {
  return {
    format: "convex-crdt-transition/v1",
    laws: [scenario.law, "delivery.converges", "delivery.pending-survives-reopen"],
    name: scenario.name,
    epoch: scenario.epoch,
    containers: scenario.containers,
    attempts: scenario.groups.map((group) => ({ id: group.id, group })),
    steps: [],
  };
}

function runEvents(
  transition: TransitionScenario,
  events: readonly ScheduleEvent[],
): {
  actualOutcomes: ReturnType<ConformanceSubject["deliver"]>[];
  expectedOutcomes: ReturnType<ConformanceSubject["deliver"]>[];
  observation: Record<string, unknown>;
} {
  let subject: ConformanceSubject = new ReferenceSubject(transition);
  let ledger = new DependencySettlementLedger(transition.attempts.map(({ group }) => group));
  const actualOutcomes: ReturnType<ConformanceSubject["deliver"]>[] = [];
  const expectedOutcomes: ReturnType<ConformanceSubject["deliver"]>[] = [];
  for (const event of events) {
    if (event.type === "deliver") {
      actualOutcomes.push(deliverAttempt(subject, transition, event.id));
      expectedOutcomes.push(ledger.deliver(event.id));
    } else {
      subject = subject.reopen();
      ledger = ledger.reopen();
    }
  }
  return { actualOutcomes, expectedOutcomes, observation: subject.observe() };
}

function runMatchesExpected(
  transition: TransitionScenario,
  events: readonly ScheduleEvent[],
  expectedObservation: Record<string, unknown>,
): boolean {
  const result = runEvents(transition, events);
  return (
    isDeepStrictEqual(result.actualOutcomes, result.expectedOutcomes) &&
    isDeepStrictEqual(result.observation, expectedObservation)
  );
}

function regressionName(scenario: Scenario, mode: string): string {
  return `${scenario.law}-${mode}`.replaceAll(/[^a-z0-9-]/gi, "-").toLowerCase();
}

function assertGeneratedSchedule(
  scenario: Scenario,
  mode: string,
  events: readonly ScheduleEvent[],
): void {
  const transition = transitionFor(scenario);
  const result = runEvents(transition, events);
  if (
    isDeepStrictEqual(result.actualOutcomes, result.expectedOutcomes) &&
    isDeepStrictEqual(result.observation, scenario.expected)
  )
    return;
  const minimized = minimizeOptionalEvents(
    events,
    (candidate) => !runMatchesExpected(transition, candidate, scenario.expected),
  );
  const minimizedResult = runEvents(transition, minimized);
  const fixture = {
    format: "convex-crdt-generated-regression/v1",
    seed: GENERATED_HISTORY_SEED,
    name: scenario.name,
    law: scenario.law,
    mode,
    scenario,
    events: minimized.map(({ required: _required, ...event }) => event),
    expected: scenario.expected,
    expectedOutcomes: minimizedResult.expectedOutcomes,
    actualOutcomes: minimizedResult.actualOutcomes,
    actual: minimizedResult.observation,
  };
  const json = `${JSON.stringify(fixture, null, 2)}\n`;
  let persisted = "";
  const directory = process.env.CRDT_REGRESSION_DIR;
  if (directory !== undefined && directory.length > 0) {
    mkdirSync(directory, { recursive: true });
    const path = `${directory}/${regressionName(scenario, mode)}.json`;
    try {
      writeFileSync(path, json, { encoding: "utf8", flag: "wx" });
      persisted = `\nPersisted minimized fixture at ${path}.`;
    } catch (error) {
      persisted = `\nCould not persist ${path} without overwriting it: ${String(error)}`;
    }
  }
  throw new Error(
    `generated DAG regression (seed ${GENERATED_HISTORY_SEED}). Set CRDT_REGRESSION_DIR to persist this minimized fixture; source files are never written by default and existing files are never overwritten.${persisted}\n${json}`,
  );
}

function* permutations<T>(items: readonly T[]): Generator<T[]> {
  if (items.length === 0) {
    yield [];
    return;
  }
  for (let index = 0; index < items.length; index += 1) {
    const head = items[index]!;
    const tail = [...items.slice(0, index), ...items.slice(index + 1)];
    for (const suffix of permutations(tail)) yield [head, ...suffix];
  }
}

describe("exhaustive small-corpus delivery schedules", () => {
  for (const { path } of manifest.cases) {
    const scenario = parseScenario(readJson(path));
    if (scenario.groups.length > 7) continue;
    it(`${path} converges across every arrival order, duplicate, and prefix reopen`, () => {
      const transition: TransitionScenario = {
        format: "convex-crdt-transition/v1",
        laws: [scenario.law, "delivery.converges", "delivery.pending-survives-reopen"],
        name: `${scenario.name} schedule exhaustion`,
        epoch: scenario.epoch,
        containers: scenario.containers,
        attempts: scenario.groups.map((group) => ({ id: group.id, group })),
        steps: [],
      };
      for (const schedule of permutations(scenario.groups.map(({ id }) => id))) {
        let subject: ConformanceSubject = new ReferenceSubject(transition);
        for (const id of schedule) {
          deliverAttempt(subject, transition, id);
          deliverAttempt(subject, transition, id);
          subject = subject.reopen();
        }
        expect(subject.observe(), schedule.join(" → ")).toEqual(scenario.expected);
      }
    });
  }
});

describe("bounded generated dependency DAGs", () => {
  const modes = ["once", "duplicate", "reopen", "duplicate-reopen"] as const;
  const histories = generatedHistories();
  const deliveries = new Map(
    histories.map((scenario) => [
      scenario.name,
      topologicalDeliveries(scenario.groups, MAX_GENERATED_GROUPS, MAX_TOPOLOGICAL_DELIVERIES),
    ]),
  );
  const scheduleExecutions = [...deliveries.values()].reduce(
    (total, orders) => total + orders.length * modes.length + 1,
    0,
  );
  const scheduleEventsCount = histories.reduce((total, scenario) => {
    const orders = deliveries.get(scenario.name)!;
    const topological = orders.reduce(
      (orderTotal, order) =>
        orderTotal +
        modes.reduce((modeTotal, mode) => modeTotal + scheduleEvents(order, mode).length, 0),
      0,
    );
    return (
      total +
      topological +
      scheduleEvents(scenario.groups.map(({ id }) => id).toReversed(), "duplicate-reopen").length
    );
  }, 0);

  it("keeps the aggregate generated schedule budget explicit and bounded", () => {
    expect(scheduleExecutions).toBeLessThanOrEqual(MAX_GENERATED_SCHEDULE_EXECUTIONS);
    expect(scheduleEventsCount).toBeLessThanOrEqual(MAX_GENERATED_SCHEDULE_EVENTS);
  });

  if (scheduleExecutions > MAX_GENERATED_SCHEDULE_EXECUTIONS) {
    throw new Error(
      `generated corpus requires ${scheduleExecutions} schedules; budget is ${MAX_GENERATED_SCHEDULE_EXECUTIONS}`,
    );
  }
  if (scheduleEventsCount > MAX_GENERATED_SCHEDULE_EVENTS) {
    throw new Error(
      `generated corpus requires ${scheduleEventsCount} events; budget is ${MAX_GENERATED_SCHEDULE_EVENTS}`,
    );
  }

  for (const scenario of histories) {
    it(`${scenario.law} enumerates every topological delivery, duplicate, and reopen mode`, () => {
      const orders = deliveries.get(scenario.name)!;
      expect(orders.length).toBeGreaterThan(1);
      expect(orders.length).toBeLessThanOrEqual(MAX_TOPOLOGICAL_DELIVERIES);
      for (const [index, delivery] of orders.entries()) {
        for (const mode of modes) {
          assertGeneratedSchedule(
            scenario,
            `topological-${index}-${mode}`,
            scheduleEvents(delivery, mode),
          );
        }
      }
      const reverseArrival = scenario.groups.map(({ id }) => id).toReversed();
      assertGeneratedSchedule(
        scenario,
        "reverse-pending-duplicate-reopen",
        scheduleEvents(reverseArrival, "duplicate-reopen"),
      );
    });
  }
});

it("generated DAGs execute every operation primitive", () => {
  const types = new Set<Operation["type"]>();
  for (const scenario of generatedHistories()) {
    for (const group of scenario.groups) {
      for (const operation of group.operations) types.add(operation.type);
    }
  }
  expect([...types].sort()).toEqual(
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
});

describe("relational future suffixes across generated primitives", () => {
  for (const scenario of generatedHistories()) {
    it(`${scenario.law} gives accepted and formerly-pending prefixes the same suffix`, () => {
      const transition = transitionFor(scenario);
      const delivery = topologicalDeliveries(
        scenario.groups,
        MAX_GENERATED_GROUPS,
        MAX_TOPOLOGICAL_DELIVERIES,
      )[0]!;
      const [ancestor, dependent, ...suffix] = delivery;
      expect(ancestor).toBeDefined();
      expect(dependent).toBeDefined();
      expect(
        scenario.groups.find(({ id }) => id === dependent)!.dependencyGroupIds.includes(ancestor!),
      ).toBe(true);

      let accepted: ConformanceSubject = new ReferenceSubject(transition);
      deliverAttempt(accepted, transition, ancestor!);
      deliverAttempt(accepted, transition, dependent!);
      accepted = accepted.reopen();

      let formerlyPending: ConformanceSubject = new ReferenceSubject(transition);
      expect(deliverAttempt(formerlyPending, transition, dependent!)).toEqual({
        status: "pending",
      });
      formerlyPending = formerlyPending.reopen();
      expect(deliverAttempt(formerlyPending, transition, ancestor!)).toEqual({
        status: "applied",
        activated: [dependent],
      });
      formerlyPending = formerlyPending.reopen();
      expect(formerlyPending.observe()).toEqual(accepted.observe());

      for (const id of suffix) {
        expect(deliverAttempt(formerlyPending, transition, id)).toEqual(
          deliverAttempt(accepted, transition, id),
        );
        expect(formerlyPending.observe()).toEqual(accepted.observe());
        formerlyPending = formerlyPending.reopen();
        accepted = accepted.reopen();
        expect(deliverAttempt(formerlyPending, transition, id)).toEqual(
          deliverAttempt(accepted, transition, id),
        );
      }
      expect(formerlyPending.observe()).toEqual(scenario.expected);
      expect(accepted.observe()).toEqual(scenario.expected);
    });
  }
});

it("equal accepted and formerly-pending prefixes accept the same future suffix", () => {
  const scenario = parseScenario(readJson("cases/sequence/occupied-gap.json"));
  const transition: TransitionScenario = {
    format: "convex-crdt-transition/v1",
    laws: ["delivery.converges", "delivery.pending-survives-reopen"],
    name: "relational future suffix",
    epoch: scenario.epoch,
    containers: scenario.containers,
    attempts: scenario.groups.map((group) => ({ id: group.id, group })),
    steps: [],
  };
  let accepted: ConformanceSubject = new ReferenceSubject(transition);
  deliverAttempt(accepted, transition, "alice:1");
  deliverAttempt(accepted, transition, "alice:2");
  accepted = accepted.reopen();

  let formerlyPending: ConformanceSubject = new ReferenceSubject(transition);
  expect(deliverAttempt(formerlyPending, transition, "alice:2")).toEqual({ status: "pending" });
  formerlyPending = formerlyPending.reopen();
  expect(deliverAttempt(formerlyPending, transition, "alice:1")).toEqual({
    status: "applied",
    activated: ["alice:2"],
  });
  formerlyPending = formerlyPending.reopen();

  expect(formerlyPending.observe()).toEqual(accepted.observe());
  expect(deliverAttempt(formerlyPending, transition, "alice:3")).toEqual(
    deliverAttempt(accepted, transition, "alice:3"),
  );
  expect(formerlyPending.observe()).toEqual(accepted.observe());
  expect(accepted.observe()).toEqual(scenario.expected);
  expect(deliverAttempt(formerlyPending, transition, "alice:3")).toEqual(
    deliverAttempt(accepted, transition, "alice:3"),
  );
});
