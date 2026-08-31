import { parseScenario, type Group, type Operation, type Scenario } from "../../src/conformance.js";
import { evaluateReference } from "./reference.js";

export const GENERATED_HISTORY_SEED = 0x0d_a6_2026;
export const MAX_GENERATED_GROUPS = 4;
export const MAX_TOPOLOGICAL_DELIVERIES = 24;
export const MAX_GENERATED_SCHEDULE_EXECUTIONS = 1_024;
export const MAX_GENERATED_SCHEDULE_EVENTS = 12_000;

type Program = {
  name: string;
  law: string;
  containers: Scenario["containers"];
  groups: Group[];
};

function group(
  actorId: string,
  counter: number,
  dependencyGroupIds: string[],
  operations: (id: string) => Operation[],
): Group {
  const id = `${actorId}:${counter}`;
  return {
    id,
    actorId,
    counter: `${counter}`,
    epoch: "1",
    dependencyGroupIds,
    operations: operations(id),
  };
}

function operationId(groupId: string, ordinal = 0): string {
  return `${groupId}:${ordinal}`;
}

function withSeededExtraDependencies(groups: Group[], seed: number): Group[] {
  let state = seed >>> 0;
  const next = (): number => {
    state ^= state << 13;
    state ^= state >>> 17;
    state ^= state << 5;
    return state >>> 0;
  };
  return groups.map((current, index) => {
    if (index < 3 || current.dependencyGroupIds.length < 2) return current;
    const dependencyGroupIds = new Set(current.dependencyGroupIds);
    for (const prior of groups.slice(0, index)) {
      if ((next() & 1) === 1) dependencyGroupIds.add(prior.id);
    }
    return { ...current, dependencyGroupIds: [...dependencyGroupIds].sort() };
  });
}

function valueProgram(): Program {
  const ids = ["value0:1", "value1:1", "value2:1", "value3:1"];
  return {
    name: "value",
    law: "register.priority",
    containers: [{ id: "value", kind: "register" }],
    groups: ids.map((_, index) =>
      group(
        `value${index}`,
        1,
        index === 0 ? [] : index < 3 ? [ids[0]!] : [ids[1]!, ids[2]!],
        (id) => [
          {
            type: "registerAssign",
            id: operationId(id),
            containerId: "value",
            value: { type: "string", value: `v${index}` },
          },
        ],
      ),
    ),
  };
}

function countProgram(): Program {
  const ids = ["count0:1", "count1:1", "count2:1", "count3:1"];
  return {
    name: "count",
    law: "count.exact",
    containers: [{ id: "count", kind: "count" }],
    groups: ids.map((_, index) =>
      group(
        `count${index}`,
        1,
        index === 0 ? [] : index < 3 ? [ids[0]!] : [ids[1]!, ids[2]!],
        (id) => [
          {
            type: "countAdd",
            id: operationId(id),
            containerId: "count",
            delta: `${index % 2 === 0 ? index + 1 : -(index + 1)}`,
          },
        ],
      ),
    ),
  };
}

function setProgram(): Program {
  const first = group("set0", 1, [], (id) => [
    {
      type: "setAdd",
      id: operationId(id),
      containerId: "set",
      value: { type: "string", value: "red" },
    },
  ]);
  const second = group("set1", 1, [first.id], (id) => [
    {
      type: "setAdd",
      id: operationId(id),
      containerId: "set",
      value: { type: "string", value: "blue" },
    },
  ]);
  const third = group("set2", 1, [first.id], (id) => [
    {
      type: "setAdd",
      id: operationId(id),
      containerId: "set",
      value: { type: "string", value: "red" },
    },
  ]);
  const fourth = group("set3", 1, [second.id, third.id], (id) => [
    {
      type: "setRetract",
      id: operationId(id),
      containerId: "set",
      value: { type: "string", value: "red" },
    },
  ]);
  return {
    name: "set",
    law: "set.observed-retraction",
    containers: [{ id: "set", kind: "set" }],
    groups: [first, second, third, fourth],
  };
}

function mapProgram(): Program {
  const first = group("map0", 1, [], (id) => [
    {
      type: "mapAssign",
      id: operationId(id),
      containerId: "map",
      key: "title",
      value: { type: "string", value: "a" },
    },
  ]);
  const second = group("map1", 1, [first.id], (id) => [
    {
      type: "mapAssign",
      id: operationId(id),
      containerId: "map",
      key: "size",
      value: { type: "integer", value: "1" },
    },
  ]);
  const third = group("map2", 1, [first.id], (id) => [
    {
      type: "mapAssign",
      id: operationId(id),
      containerId: "map",
      key: "title",
      value: { type: "string", value: "b" },
    },
  ]);
  const fourth = group("map3", 1, [second.id, third.id], (id) => [
    {
      type: "mapRetract",
      id: operationId(id),
      containerId: "map",
      key: "title",
    },
  ]);
  return {
    name: "map",
    law: "map.observed-retraction",
    containers: [{ id: "map", kind: "map" }],
    groups: [first, second, third, fourth],
  };
}

function sequenceProgram(): Program {
  const first = group("sequence0", 1, [], (id) => [
    {
      type: "sequenceInsert",
      id: operationId(id),
      containerId: "sequence",
      elementId: operationId(id),
      afterPositionId: null,
      value: { type: "string", value: "A" },
    },
  ]);
  const second = group("sequence1", 1, [first.id], (id) => [
    {
      type: "sequenceInsert",
      id: operationId(id),
      containerId: "sequence",
      elementId: operationId(id),
      afterPositionId: first.operations[0]!.id,
      value: { type: "string", value: "B" },
    },
  ]);
  const third = group("sequence2", 1, [second.id], (id) => [
    {
      type: "sequenceMove",
      id: operationId(id),
      containerId: "sequence",
      elementId: first.operations[0]!.id,
      afterPositionId: second.operations[0]!.id,
    },
  ]);
  const fourth = group("sequence3", 1, [second.id], (id) => [
    {
      type: "sequenceRetract",
      id: operationId(id),
      containerId: "sequence",
      elementId: second.operations[0]!.id,
    },
  ]);
  return {
    name: "sequence",
    law: "sequence.stable-placement",
    containers: [{ id: "sequence", kind: "sequence" }],
    groups: [first, second, third, fourth],
  };
}

function textProgram(): Program {
  const first = group("text0", 1, [], (id) => [
    {
      type: "textInsert",
      id: operationId(id),
      containerId: "text",
      afterScalarId: null,
      text: "AB",
    },
  ]);
  const second = group("text1", 1, [first.id], (id) => [
    {
      type: "textInsert",
      id: operationId(id),
      containerId: "text",
      afterScalarId: `${first.operations[0]!.id}/0`,
      text: "X",
    },
  ]);
  const third = group("text2", 1, [first.id], (id) => [
    {
      type: "textMarkAssign",
      id: operationId(id),
      containerId: "text",
      scalarIds: [`${first.operations[0]!.id}/1`],
      key: "bold",
      value: { type: "boolean", value: true },
      affinity: { start: "fixed", end: "fixed" },
    },
  ]);
  const fourth = group("text3", 1, [second.id, third.id], (id) => [
    {
      type: "textRetract",
      id: operationId(id),
      containerId: "text",
      scalarIds: [`${first.operations[0]!.id}/0`],
    },
    {
      type: "textMarkRetract",
      id: operationId(id, 1),
      containerId: "text",
      scalarIds: [`${first.operations[0]!.id}/1`],
      key: "bold",
      affinity: { start: "fixed", end: "fixed" },
    },
  ]);
  return {
    name: "text",
    law: "text.scalar-identity",
    containers: [{ id: "text", kind: "text" }],
    groups: [first, second, third, fourth],
  };
}

function treeProgram(): Program {
  const first = group("tree0", 1, [], (id) => [
    {
      type: "treeInsert",
      id: operationId(id),
      containerId: "tree",
      nodeId: operationId(id),
      parentNodeId: null,
      afterPositionId: null,
      value: { type: "string", value: "A" },
    },
    {
      type: "treeInsert",
      id: operationId(id, 1),
      containerId: "tree",
      nodeId: operationId(id, 1),
      parentNodeId: null,
      afterPositionId: operationId(id),
      value: { type: "string", value: "B" },
    },
  ]);
  const second = group("tree1", 1, [first.id], (id) => [
    {
      type: "treeMove",
      id: operationId(id),
      containerId: "tree",
      nodeId: first.operations[0]!.id,
      parentNodeId: first.operations[1]!.id,
      afterPositionId: null,
    },
  ]);
  const third = group("tree2", 1, [first.id], (id) => [
    {
      type: "treeMove",
      id: operationId(id),
      containerId: "tree",
      nodeId: first.operations[1]!.id,
      parentNodeId: first.operations[0]!.id,
      afterPositionId: null,
    },
  ]);
  const fourth = group("tree3", 1, [second.id, third.id], (id) => [
    {
      type: "treeRetract",
      id: operationId(id),
      containerId: "tree",
      nodeId: first.operations[1]!.id,
    },
  ]);
  return {
    name: "tree",
    law: "tree.cycle-fallback",
    containers: [{ id: "tree", kind: "tree" }],
    groups: [first, second, third, fourth],
  };
}

function compositionProgram(): Program {
  const first = group("composition0", 1, [], (id) => [
    {
      type: "containerCreate",
      id: operationId(id),
      kind: "text",
      owner: { operationId: operationId(id, 1), path: [] },
    },
    {
      type: "registerAssign",
      id: operationId(id, 1),
      containerId: "root",
      value: { type: "container", containerId: operationId(id), kind: "text" },
    },
    {
      type: "textInsert",
      id: operationId(id, 2),
      containerId: operationId(id),
      afterScalarId: null,
      text: "A",
    },
  ]);
  const second = group("composition1", 1, [first.id], (id) => [
    {
      type: "textInsert",
      id: operationId(id),
      containerId: first.operations[0]!.id,
      afterScalarId: `${first.operations[2]!.id}/0`,
      text: "B",
    },
  ]);
  const third = group("composition2", 1, [second.id], (id) => [
    {
      type: "textMarkAssign",
      id: operationId(id),
      containerId: first.operations[0]!.id,
      scalarIds: [`${second.operations[0]!.id}/0`],
      key: "bold",
      value: { type: "boolean", value: true },
      affinity: { start: "fixed", end: "fixed" },
    },
  ]);
  const fourth = group("composition3", 1, [first.id], (id) => [
    {
      type: "textInsert",
      id: operationId(id),
      containerId: first.operations[0]!.id,
      afterScalarId: `${first.operations[2]!.id}/0`,
      text: "C",
    },
  ]);
  return {
    name: "container-composition",
    law: "container.composition",
    containers: [{ id: "root", kind: "register" }],
    groups: [first, second, third, fourth],
  };
}

function visibilityProgram(): Program {
  const first = group("visibility", 1, [], (id) => [
    {
      type: "sequenceInsert",
      id: operationId(id),
      containerId: "sequence",
      elementId: operationId(id),
      afterPositionId: null,
      value: { type: "string", value: "A" },
    },
  ]);
  const second = group("observer", 1, [first.id], (id) => [
    {
      type: "sequenceMove",
      id: operationId(id),
      containerId: "sequence",
      elementId: first.operations[0]!.id,
      afterPositionId: null,
    },
  ]);
  const third = group("visibility", 2, [first.id], (id) => [
    {
      type: "groupVisibilityAssign",
      id: operationId(id),
      groupId: first.id,
      visible: false,
    },
  ]);
  const fourth = group("visibility", 3, [second.id, third.id], (id) => [
    {
      type: "groupVisibilityAssign",
      id: operationId(id),
      groupId: first.id,
      visible: true,
    },
  ]);
  return {
    name: "group-visibility",
    law: "group.actor-scoped-visibility",
    containers: [{ id: "sequence", kind: "sequence" }],
    groups: [first, second, third, fourth],
  };
}

export function generatedHistories(): Scenario[] {
  const programs = [
    valueProgram(),
    countProgram(),
    setProgram(),
    mapProgram(),
    sequenceProgram(),
    textProgram(),
    treeProgram(),
    compositionProgram(),
    visibilityProgram(),
  ];
  return programs.map((program, index) => {
    const groups = withSeededExtraDependencies(
      program.groups,
      GENERATED_HISTORY_SEED ^ ((index + 1) * 0x9e37_79b1),
    );
    const provisional: Scenario = {
      format: "convex-crdt-scenario/v1",
      law: program.law,
      name: `generated ${program.name} dependency DAG seed ${GENERATED_HISTORY_SEED}`,
      epoch: "1",
      containers: program.containers,
      groups,
      deliveries: [groups.map(({ id }) => id)],
      prefixes: [],
      expected: {},
    };
    const expected = evaluateReference(
      provisional,
      groups.map(({ id }) => id),
    );
    return parseScenario({ ...provisional, expected });
  });
}
