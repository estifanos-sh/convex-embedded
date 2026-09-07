import fc from "fast-check";
import { expect, it } from "vitest";

import { parseScenario, type Group, type Operation, type Scenario } from "../src/conformance.js";
import { evaluateReference } from "./support/reference.js";

const OPERATION_CONTENT_SEED = 0x51e0_2026;
const OPERATION_CONTENT_RUNS = 512;
const MOVE_ACTORS = ["a", "b", "m", "z", "é", "Ω"] as const;

type GeneratedProgram = {
  values: string[];
  targetRaw: number;
  firstAnchorRaw: number;
  secondAnchorRaw: number;
  moveActors: string[];
  retractTarget: boolean;
  retractRaw: number;
  laterValue: string;
  deliveryRanks: number[];
};

type Priority = readonly [height: number, actor: string, counter: number, ordinal: number];
type Placement = {
  id: string;
  elementId: string;
  afterPositionId: string | null;
  priority: Priority;
};

function compareUtf8(left: string, right: string): number {
  const encoder = new TextEncoder();
  const leftBytes = encoder.encode(left);
  const rightBytes = encoder.encode(right);
  const length = Math.min(leftBytes.length, rightBytes.length);
  for (let index = 0; index < length; index += 1) {
    const difference = leftBytes[index]! - rightBytes[index]!;
    if (difference !== 0) return difference;
  }
  return leftBytes.length - rightBytes.length;
}

function comparePriority(left: Priority, right: Priority): number {
  return (
    left[0] - right[0] || compareUtf8(left[1], right[1]) || left[2] - right[2] || left[3] - right[3]
  );
}

function group(actorId: string, dependencies: string[], operations: Operation[]): Group {
  return {
    id: `${actorId}:1`,
    actorId,
    counter: "1",
    epoch: "1",
    dependencyGroupIds: dependencies,
    operations,
  };
}

function normalized(program: GeneratedProgram): {
  target: number;
  anchors: readonly [number | null, number | null];
  retract: number;
  actors: readonly [string, string];
} {
  const target = program.targetRaw % program.values.length;
  const alternatives = program.values
    .map((_value, index) => index)
    .filter((index) => index !== target);
  const anchor = (raw: number): number | null => {
    const selected = raw % (alternatives.length + 1);
    return selected === alternatives.length ? null : alternatives[selected]!;
  };
  return {
    target,
    anchors: [anchor(program.firstAnchorRaw), anchor(program.secondAnchorRaw)],
    retract: program.retractTarget
      ? target
      : alternatives[program.retractRaw % alternatives.length]!,
    actors: [program.moveActors[0]!, program.moveActors[1]!],
  };
}

function scenarioFor(program: GeneratedProgram): Scenario {
  const { target, anchors, retract, actors } = normalized(program);
  const seedOperations: Operation[] = program.values.map((value, ordinal) => ({
    type: "sequenceInsert",
    id: `seed:1:${ordinal}`,
    containerId: "sequence",
    elementId: `seed:1:${ordinal}`,
    afterPositionId: ordinal === 0 ? null : `seed:1:${ordinal - 1}`,
    value: { type: "string", value },
  }));
  const seed = group("seed", [], seedOperations);
  const moves = actors.map((actor, index) =>
    group(
      actor,
      [seed.id],
      [
        {
          type: "sequenceMove",
          id: `${actor}:1:0`,
          containerId: "sequence",
          elementId: `seed:1:${target}`,
          afterPositionId: anchors[index] === null ? null : `seed:1:${anchors[index]}`,
        },
      ],
    ),
  );
  const retractGroup = group(
    "retract",
    [seed.id],
    [
      {
        type: "sequenceRetract",
        id: "retract:1:0",
        containerId: "sequence",
        elementId: `seed:1:${retract}`,
      },
    ],
  );
  const losingActor = compareUtf8(actors[0], actors[1]) < 0 ? actors[0] : actors[1];
  const later = group("later", [moves[0]!.id, moves[1]!.id, retractGroup.id].sort(compareUtf8), [
    {
      type: "sequenceInsert",
      id: "later:1:0",
      containerId: "sequence",
      elementId: "later:1:0",
      afterPositionId: `${losingActor}:1:0`,
      value: { type: "string", value: program.laterValue },
    },
  ]);
  const groups = [seed, ...moves, retractGroup, later];
  const delivery = groups
    .map((current, index) => ({
      id: current.id,
      rank: program.deliveryRanks[index] ?? index,
      index,
    }))
    .sort((left, right) => left.rank - right.rank || right.index - left.index)
    .map(({ id }) => id);
  return parseScenario({
    format: "convex-crdt-scenario/v1",
    law: "sequence.stable-placement",
    name: `generated operation content seed ${OPERATION_CONTENT_SEED}`,
    epoch: "1",
    containers: [{ id: "sequence", kind: "sequence" }],
    groups,
    deliveries: [delivery],
    prefixes: [],
    expected: {},
  });
}

function model(program: GeneratedProgram): Record<string, unknown> {
  const { target, anchors, retract, actors } = normalized(program);
  const values = new Map(
    program.values.map((value, ordinal) => [`seed:1:${ordinal}`, { type: "string", value }]),
  );
  values.set("later:1:0", { type: "string", value: program.laterValue });
  const placements: Placement[] = program.values.map((_value, ordinal) => ({
    id: `seed:1:${ordinal}`,
    elementId: `seed:1:${ordinal}`,
    afterPositionId: ordinal === 0 ? null : `seed:1:${ordinal - 1}`,
    priority: [0, "seed", 1, ordinal],
  }));
  for (const [index, actor] of actors.entries()) {
    placements.push({
      id: `${actor}:1:0`,
      elementId: `seed:1:${target}`,
      afterPositionId: anchors[index] === null ? null : `seed:1:${anchors[index]}`,
      priority: [1, actor, 1, 0],
    });
  }
  const losingActor = compareUtf8(actors[0], actors[1]) < 0 ? actors[0] : actors[1];
  placements.push({
    id: "later:1:0",
    elementId: "later:1:0",
    afterPositionId: `${losingActor}:1:0`,
    priority: [2, "later", 1, 0],
  });
  const winners = new Map<string, Placement>();
  const children = new Map<string | null, Placement[]>();
  for (const placement of placements) {
    const previous = winners.get(placement.elementId);
    if (previous === undefined || comparePriority(previous.priority, placement.priority) < 0) {
      winners.set(placement.elementId, placement);
    }
    const bucket = children.get(placement.afterPositionId) ?? [];
    bucket.push(placement);
    children.set(placement.afterPositionId, bucket);
  }
  for (const bucket of children.values()) {
    bucket.sort((left, right) => comparePriority(right.priority, left.priority));
  }
  const ordered: string[] = [];
  const visit = (anchor: string | null, visiting = new Set<string>()): void => {
    for (const placement of children.get(anchor) ?? []) {
      if (visiting.has(placement.id)) continue;
      visiting.add(placement.id);
      if (
        winners.get(placement.elementId)?.id === placement.id &&
        placement.elementId !== `seed:1:${retract}`
      ) {
        ordered.push(placement.elementId);
      }
      visit(placement.id, visiting);
      visiting.delete(placement.id);
    }
  };
  visit(null);
  return {
    sequence: {
      kind: "sequence",
      elements: ordered.map((id) => ({ id, value: values.get(id) })),
    },
  };
}

it("differentiates randomized sequence operation content from a simple placement model", () => {
  fc.assert(
    fc.property(
      fc.record({
        values: fc.array(fc.string({ maxLength: 4 }), { minLength: 2, maxLength: 6 }),
        targetRaw: fc.nat(),
        firstAnchorRaw: fc.nat(),
        secondAnchorRaw: fc.nat(),
        moveActors: fc.uniqueArray(fc.constantFrom(...MOVE_ACTORS), {
          minLength: 2,
          maxLength: 2,
        }),
        retractTarget: fc.boolean(),
        retractRaw: fc.nat(),
        laterValue: fc.string({ maxLength: 4 }),
        deliveryRanks: fc.array(fc.integer(), { minLength: 5, maxLength: 5 }),
      }),
      (program) => {
        const scenario = scenarioFor(program);
        expect(evaluateReference(scenario, scenario.deliveries[0]!)).toEqual(model(program));
      },
    ),
    { numRuns: OPERATION_CONTENT_RUNS, seed: OPERATION_CONTENT_SEED },
  );
});
