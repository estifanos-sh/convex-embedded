import { describe, expect, test } from "vitest";

import type { FieldEngine } from "../../../src/component/merge/engine";
import type { ContextLeaf } from "../../../src/merge/clock";
import type { Requirement } from "../../../src/merge/requirement";
import {
  ACTOR,
  engineOf,
  frame,
  groupId,
  HIGH,
  holds,
  LOW,
  operationId as op,
  OTHER,
  THIRD,
} from "../../testkit/merge/requirement";

const TREE = op(ACTOR, 0n, 0);
const P = op(ACTOR, 0n, 2);
const Q = op(ACTOR, 0n, 3);
const N = op(ACTOR, 0n, 4);
const S = op(ACTOR, 0n, 5);

const insert = (parent: Uint8Array | null, after: Uint8Array | null, value: string) =>
  ({ type: "treeInsert", address: TREE, parent, after, value: { kind: "string", value } }) as const;
const move = (nodeId: Uint8Array, parent: Uint8Array | null, after: Uint8Array | null) =>
  ({ type: "treeMove", address: TREE, nodeId, parent, after }) as const;

/** P and Q and S at the root, N under P; each node's placement is its own insert. */
const base = frame(
  ACTOR,
  0n,
  [],
  [
    { type: "containerCreate", kind: 6 },
    {
      type: "mapAssign",
      address: null,
      key: new TextEncoder().encode("t"),
      value: { kind: "container", operationId: TREE },
    },
    insert(null, null, "p"),
    insert(null, P, "q"),
    insert(P, null, "n"),
    insert(null, Q, "s"),
  ],
);
const afterBase: ContextLeaf[] = [{ actor: ACTOR, counter: 0n, height: 1n }];
const after = (actor: Uint8Array, counter: bigint, height: bigint): ContextLeaf[] => [
  ...afterBase,
  { actor, counter, height },
];

const on = (node: Uint8Array, placement: Uint8Array | null): Requirement => ({
  address: TREE,
  selector: { kind: "node", node },
  holds: "operation",
  operation: placement,
});
const candidate = (...requirements: readonly Requirement[]) =>
  frame(
    THIRD,
    0n,
    afterBase,
    [
      {
        type: "mapAssign",
        address: null,
        key: new TextEncoder().encode("x"),
        value: { kind: "string", value: "1" },
      },
    ],
    requirements,
  );
const held = (engine: FieldEngine, node: Uint8Array, placement: Uint8Array | null) =>
  holds(engine, "doc", [candidate(on(node, placement))]);

describe("tree placement requirements", () => {
  test("T1: holds for exactly the current placement, absent only for a node not present", () => {
    const engine = engineOf(base);
    expect(held(engine, N, N)).toBe(true);
    expect(held(engine, N, null)).toBe(false);
    expect(held(engine, N, P)).toBe(false);
    expect(held(engine, op(OTHER, 9n, 0), null)).toBe(true);
    expect(held(engine, op(OTHER, 9n, 0), N)).toBe(false);
  });

  test("T2: moving away and back to the same place refuses", () => {
    const away = frame(OTHER, 0n, afterBase, [move(N, Q, null)]);
    const back = frame(OTHER, 1n, after(OTHER, 0n, 2n), [move(N, P, null)]);
    const engine = engineOf(base, away, back);
    expect(engine.materialize("doc")).toEqual(engineOf(base).materialize("doc"));
    expect(held(engine, N, N)).toBe(false);
    expect(held(engine, N, op(OTHER, 1n, 0))).toBe(true);
  });

  test("T3: a concurrent move that loses leaves the observed placement holding", () => {
    const low = frame(LOW, 0n, afterBase, [move(N, Q, null)]);
    const high = frame(HIGH, 0n, afterBase, [move(N, S, null)]);
    const observedLow = held(engineOf(base, low), N, op(LOW, 0n, 0));
    const observedHigh = held(engineOf(base, high), N, op(HIGH, 0n, 0));
    expect([observedLow, observedHigh]).toEqual([true, true]);
    const both = engineOf(base, low, high);
    const outcomes = [held(both, N, op(LOW, 0n, 0)), held(both, N, op(HIGH, 0n, 0))];
    expect(outcomes.filter(Boolean)).toHaveLength(1);
  });

  test("T3: the move cycle-breaking discards leaves the node's prior placement holding", () => {
    const pUnderQ = frame(LOW, 0n, afterBase, [move(P, Q, null)]);
    const qUnderP = frame(HIGH, 0n, afterBase, [move(Q, P, null)]);
    const engine = engineOf(base, pUnderQ, qUnderP);
    const kept = [held(engine, P, P), held(engine, Q, Q)];
    const moved = [held(engine, P, op(LOW, 0n, 0)), held(engine, Q, op(HIGH, 0n, 0))];
    expect(kept.filter(Boolean)).toHaveLength(1);
    expect(moved).toEqual(kept.map((held) => !held));
  });

  test("T4: moving an ancestor leaves the node's own placement holding", () => {
    const engine = engineOf(base, frame(OTHER, 0n, afterBase, [move(P, S, null)]));
    expect(held(engine, N, N)).toBe(true);
  });

  test("T5: retracting the node, or an ancestor, makes it absent", () => {
    const self = engineOf(
      base,
      frame(OTHER, 0n, afterBase, [{ type: "treeRetract", address: TREE, nodeId: N }]),
    );
    expect(held(self, N, N)).toBe(false);
    expect(held(self, N, null)).toBe(true);
    const ancestor = engineOf(
      base,
      frame(OTHER, 0n, afterBase, [{ type: "treeRetract", address: TREE, nodeId: P }]),
    );
    expect(held(ancestor, N, N)).toBe(false);
    expect(held(ancestor, N, null)).toBe(true);
  });

  test("T6: other nodes' inserts and moves, even adjacent, leave it holding", () => {
    const engine = engineOf(
      base,
      frame(OTHER, 0n, afterBase, [insert(P, N, "beside"), insert(P, null, "before")]),
      frame(LOW, 0n, afterBase, [move(S, P, N), move(Q, null, null)]),
    );
    expect(held(engine, N, N)).toBe(true);
  });

  test("a hidden move does not hold; the visible placement it covered does", () => {
    const moved = frame(OTHER, 0n, afterBase, [move(N, Q, null)]);
    const hidden = frame(OTHER, 1n, after(OTHER, 0n, 2n), [
      { type: "groupVisibilityAssign", groupId: groupId(OTHER, 0n), visible: false },
    ]);
    expect(held(engineOf(base, moved), N, op(OTHER, 0n, 0))).toBe(true);
    const engine = engineOf(base, moved, hidden);
    expect(held(engine, N, op(OTHER, 0n, 0))).toBe(false);
    expect(held(engine, N, N)).toBe(true);
  });

  test("refuses a tree selection on a map and evidence naming a non-placement operation", () => {
    const engine = engineOf(base);
    const onMap: Requirement = {
      address: null,
      selector: { kind: "node", node: N },
      holds: "operation",
      operation: N,
    };
    expect(holds(engine, "doc", [candidate(onMap)])).toBe(false);
    expect(held(engine, N, op(ACTOR, 0n, 1))).toBe(false);
    expect(held(engine, N, TREE)).toBe(false);
  });

  test("T8: a node of another tree never satisfies a requirement on this one", () => {
    const OTHER_TREE = op(OTHER, 0n, 0);
    const foreign = op(OTHER, 0n, 2);
    const second = frame(OTHER, 0n, afterBase, [
      { type: "containerCreate", kind: 6 },
      {
        type: "mapAssign",
        address: null,
        key: new TextEncoder().encode("u"),
        value: { kind: "container", operationId: OTHER_TREE },
      },
      {
        type: "treeInsert",
        address: OTHER_TREE,
        parent: null,
        after: null,
        value: { kind: "string", value: "b" },
      },
    ]);
    const engine = engineOf(base, second);
    expect(held(engine, foreign, null)).toBe(false);
    expect(held(engine, foreign, foreign)).toBe(false);
    expect(held(engine, N, N)).toBe(true);
  });

  test("judges a later frame against an earlier frame's move in one update", () => {
    const moving = frame(THIRD, 0n, afterBase, [move(N, Q, null)], [on(N, N)]);
    const next = frame(
      THIRD,
      1n,
      after(THIRD, 0n, 2n),
      [
        {
          type: "mapAssign",
          address: null,
          key: new TextEncoder().encode("y"),
          value: { kind: "string", value: "2" },
        },
      ],
      [on(N, op(THIRD, 0n, 0))],
    );
    expect(holds(engineOf(base), "doc", [moving, next])).toBe(true);
  });
});
