import { describe, expect, test } from "vitest";

import type { ContextLeaf } from "../../../src/merge/clock";
import { Frame } from "../../../src/merge/frame";
import type { AuthoredOperation } from "../../../src/merge/operation";
import type { PointSelector, Requirement } from "../../../src/merge/requirement";
import type { MergeValue } from "../../../src/merge/value";
import {
  ACTOR,
  engineOf,
  frame,
  holds,
  operationId,
  OTHER,
  refusal,
  THIRD,
} from "../../testkit/merge/requirement";

const encoder = new TextEncoder();
const text = (value: string): MergeValue => ({ kind: "string", value });
const at = (ordinal: number) => operationId(ACTOR, 0n, ordinal);
const publish = (key: string, container: Uint8Array): AuthoredOperation => ({
  type: "mapAssign",
  address: null,
  key: encoder.encode(key),
  value: { kind: "container", operationId: container },
});

const CELL = at(0);
const SET = at(3);
const TREE = at(6);
const LIST = at(9);
const assigned = at(2);
const added = at(5);
const node = at(8);
const element = at(11);
const fill = at(12);

const base = frame(
  ACTOR,
  0n,
  [],
  [
    { type: "containerCreate", kind: 0 },
    publish("cell", CELL),
    { type: "cellAssign", address: CELL, value: text("circle") },
    { type: "containerCreate", kind: 2 },
    publish("set", SET),
    { type: "setAdd", address: SET, value: text("a") },
    { type: "containerCreate", kind: 6 },
    publish("tree", TREE),
    { type: "treeInsert", address: TREE, parent: null, after: null, value: text("n") },
    { type: "containerCreate", kind: 4 },
    publish("list", LIST),
    { type: "sequenceInsert", address: LIST, after: null, value: text("e") },
    { type: "mapAssign", address: null, key: encoder.encode("fill"), value: text("red") },
  ],
);
const afterBase: ContextLeaf[] = [{ actor: ACTOR, counter: 0n, height: 1n }];

const required = {
  cell: { address: CELL, selector: { kind: "cell" }, holds: "operation", operation: assigned },
  map: {
    address: null,
    selector: { kind: "map", key: "fill" },
    holds: "operation",
    operation: fill,
  },
  set: {
    address: SET,
    selector: { kind: "set", member: text("a") },
    holds: "operation",
    operation: added,
  },
  node: { address: TREE, selector: { kind: "node", node }, holds: "operation", operation: node },
  element: {
    address: LIST,
    selector: { kind: "element", element },
    holds: "operation",
    operation: element,
  },
} satisfies Record<string, Requirement>;

const guarded = (requirements: readonly Requirement[]) =>
  frame(
    THIRD,
    0n,
    afterBase,
    [{ type: "mapAssign", address: null, key: encoder.encode("stroke"), value: text("1") }],
    requirements,
  );

/** One concurrent edit that breaks exactly one kind's observed slot. */
const breaks: Record<keyof typeof required, AuthoredOperation> = {
  cell: { type: "cellAssign", address: CELL, value: text("circle") },
  map: { type: "mapAssign", address: null, key: encoder.encode("fill"), value: text("red") },
  set: { type: "setRetract", address: SET, value: text("a") },
  node: { type: "treeMove", address: TREE, nodeId: node, parent: null, after: null },
  element: { type: "sequenceRetract", address: LIST, elementId: element },
};

describe("requirements across every kind in one group", () => {
  test("a group requiring every kind is admitted while all five hold", () => {
    expect(holds(engineOf(base), "doc", [guarded(Object.values(required))])).toBe(true);
  });

  test.each(Object.keys(breaks) as (keyof typeof required)[])(
    "one broken %s refuses the whole group, and only that requirement broke",
    (kind) => {
      const engine = engineOf(base, frame(OTHER, 0n, afterBase, [breaks[kind]]));
      expect(holds(engine, "doc", [guarded(Object.values(required))])).toBe(false);
      const others = Object.entries(required)
        .filter(([name]) => name !== kind)
        .map(([, requirement]) => requirement);
      expect(holds(engine, "doc", [guarded(others)])).toBe(true);
    },
  );

  test("a later frame of one update may require what an earlier frame authored", () => {
    const first = frame(THIRD, 0n, afterBase, [
      { type: "setAdd", address: SET, value: text("b") },
      { type: "treeMove", address: TREE, nodeId: node, parent: null, after: null },
      { type: "sequenceInsert", address: LIST, after: element, value: text("f") },
    ]);
    const own = (ordinal: number) => operationId(THIRD, 0n, ordinal);
    const second = frame(
      THIRD,
      1n,
      [...afterBase, { actor: THIRD, counter: 0n, height: 2n }],
      [{ type: "mapAssign", address: null, key: encoder.encode("stroke"), value: text("2") }],
      [
        {
          address: SET,
          selector: { kind: "set", member: text("b") },
          holds: "operation",
          operation: own(0),
        },
        { address: TREE, selector: { kind: "node", node }, holds: "operation", operation: own(1) },
        {
          address: LIST,
          selector: { kind: "element", element: own(2) },
          holds: "operation",
          operation: own(2),
        },
      ],
    );
    expect(holds(engineOf(base), "doc", [first, second])).toBe(true);
    expect(holds(engineOf(base), "doc", [second])).toBe(false);
  });
});

describe("requirement slots on one address", () => {
  const header = (requirements: readonly Requirement[]) => ({
    groupId: operationId(THIRD, 0n, 0).slice(0, 24),
    epoch: 0n,
    authorContextRoot: new Uint8Array(32),
    authorContext: [],
    requirements,
  });
  const write: AuthoredOperation = {
    type: "mapAssign",
    address: null,
    key: encoder.encode("x"),
    value: text("1"),
  };
  const slot = (selector: PointSelector): Requirement => ({
    address: SET,
    selector,
    holds: "operation",
    operation: null,
  });

  test("different selector tags on one address are different slots", () => {
    const distinct = [
      slot({ kind: "cell" }),
      slot({ kind: "map", key: "x" }),
      slot({ kind: "set", member: text("x") }),
      slot({ kind: "node", node }),
      slot({ kind: "element", element: node }),
    ];
    const encoded = new Frame(header(distinct), [write]);
    expect(Frame.decode(encoded.bytes).requirements).toEqual(distinct);
  });

  test("the same slot bytes twice are not canonical", () => {
    for (const selector of [
      { kind: "map", key: "x" },
      { kind: "set", member: text("x") },
      { kind: "node", node },
      { kind: "element", element: node },
    ] satisfies Requirement["selector"][]) {
      const twice = [slot(selector), { ...slot(selector), operation: node }];
      expect(refusal(() => Frame.decode(new Frame(header(twice), [write]).bytes))).toBe(
        "nonCanonical",
      );
    }
  });
});
