import { describe, expect, test } from "vitest";

import type { ContextLeaf } from "../../../src/merge/clock";
import type { Requirement } from "../../../src/merge/requirement";
import type { MergeValue } from "../../../src/merge/value";
import {
  ACTOR,
  engineOf,
  frame,
  groupId,
  holds,
  LOW,
  operationId,
  OTHER,
  THIRD,
} from "../../testkit/merge/requirement";

const text = (value: string): MergeValue => ({ kind: "string", value });
const add = (value: MergeValue) => ({ type: "setAdd", address: null, value }) as const;
const retract = (value: MergeValue) => ({ type: "setRetract", address: null, value }) as const;
const member = (value: MergeValue, operation: Uint8Array | null): Requirement => ({
  address: null,
  selector: { kind: "set", member: value },
  holds: "operation",
  operation,
});

const A = operationId(ACTOR, 0n, 0);
const base = frame(ACTOR, 0n, [], [add(text("a")), add(text("b"))]);
const afterBase: ContextLeaf[] = [{ actor: ACTOR, counter: 0n, height: 1n }];
const after = (...leaves: ContextLeaf[]) => [...afterBase, ...leaves];
const candidate = (...requirements: Requirement[]) =>
  frame(THIRD, 0n, afterBase, [add(text("z"))], requirements);

describe("set member requirement laws", () => {
  test("S1: the observed add holds while it is live; absence holds only while no add is", () => {
    const engine = engineOf(base);
    expect(holds(engine, "set", [candidate(member(text("a"), A))])).toBe(true);
    expect(holds(engine, "set", [candidate(member(text("c"), null))])).toBe(true);
    expect(holds(engine, "set", [candidate(member(text("a"), null))])).toBe(false);
  });

  test("S2: a retract and re-add of the member refuses, by any actor", () => {
    const removed = frame(OTHER, 0n, afterBase, [retract(text("a"))]);
    const restored = frame(OTHER, 1n, after({ actor: OTHER, counter: 0n, height: 2n }), [
      add(text("a")),
    ]);
    const engine = engineOf(base, removed, restored);
    expect(engine.materialize("set")).toEqual(engineOf(base).materialize("set"));
    expect(holds(engine, "set", [candidate(member(text("a"), A))])).toBe(false);
  });

  test("S3: another add of the member, concurrent or later, leaves the requirement holding", () => {
    const concurrent = frame(OTHER, 0n, [], [add(text("a"))]);
    const later = frame(LOW, 0n, afterBase, [add(text("a"))]);
    expect(holds(engineOf(base, concurrent), "set", [candidate(member(text("a"), A))])).toBe(true);
    expect(holds(engineOf(base, later), "set", [candidate(member(text("a"), A))])).toBe(true);
  });

  test("S4: retracting the observed add refuses though another add keeps the member", () => {
    const B = operationId(OTHER, 0n, 0);
    const concurrent = frame(OTHER, 0n, [], [add(text("a"))]);
    const retracted = frame(LOW, 0n, afterBase, [retract(text("a"))]);
    const engine = engineOf(base, concurrent, retracted);
    expect(engine.materialize("set")).toContain("a");
    expect(holds(engine, "set", [candidate(member(text("a"), A))])).toBe(false);
    expect(holds(engine, "set", [candidate(member(text("a"), B))])).toBe(true);
  });

  test("S5: edits to other members never refuse it", () => {
    const churn = [
      frame(OTHER, 0n, afterBase, [retract(text("b"))]),
      frame(LOW, 0n, afterBase, [add(text("c")), add(text("d"))]),
    ];
    expect(holds(engineOf(base, ...churn), "set", [candidate(member(text("a"), A))])).toBe(true);
  });

  test("S6: evidence naming another member's add, or no add at all, refuses", () => {
    const Bsame = operationId(ACTOR, 0n, 1);
    const retraction = frame(OTHER, 0n, afterBase, [retract(text("b"))]);
    const R = operationId(OTHER, 0n, 0);
    expect(holds(engineOf(base), "set", [candidate(member(text("a"), Bsame))])).toBe(false);
    expect(holds(engineOf(base, retraction), "set", [candidate(member(text("b"), R))])).toBe(false);
    expect(
      holds(engineOf(base), "set", [candidate(member(text("a"), operationId(OTHER, 7n, 0)))]),
    ).toBe(false);
  });

  test("a hidden observed add does not hold", () => {
    const B = operationId(OTHER, 0n, 0);
    const added = frame(OTHER, 0n, afterBase, [add(text("q"))]);
    const hidden = frame(OTHER, 1n, after({ actor: OTHER, counter: 0n, height: 2n }), [
      { type: "groupVisibilityAssign", groupId: groupId(OTHER, 0n), visible: false },
    ]);
    expect(holds(engineOf(base, added), "set", [candidate(member(text("q"), B))])).toBe(true);
    expect(holds(engineOf(base, added, hidden), "set", [candidate(member(text("q"), B))])).toBe(
      false,
    );
    expect(holds(engineOf(base, added, hidden), "set", [candidate(member(text("q"), null))])).toBe(
      true,
    );
  });

  test("a retraction that never saw the observed add leaves it holding", () => {
    const blind = frame(OTHER, 0n, [], [retract(text("a"))]);
    const engine = engineOf(base, blind);
    expect(engine.materialize("set")).toContain("a");
    expect(holds(engine, "set", [candidate(member(text("a"), A))])).toBe(true);
  });

  test("an observed add hidden and shown again is the same contribution and holds", () => {
    const B = operationId(OTHER, 0n, 0);
    const added = frame(OTHER, 0n, afterBase, [add(text("q"))]);
    const toggle = (counter: bigint, visible: boolean, height: bigint) =>
      frame(OTHER, counter, after({ actor: OTHER, counter: counter - 1n, height }), [
        { type: "groupVisibilityAssign", groupId: groupId(OTHER, 0n), visible },
      ]);
    const engine = engineOf(base, added, toggle(1n, false, 2n), toggle(2n, true, 3n));
    expect(holds(engine, "set", [candidate(member(text("q"), B))])).toBe(true);
  });

  test("S8: evidence naming an add of the member in another set refuses", () => {
    const nested = operationId(ACTOR, 0n, 0);
    const inNested = operationId(ACTOR, 0n, 2);
    const seeded = frame(
      ACTOR,
      0n,
      [],
      [
        { type: "containerCreate", kind: 2 },
        add({ kind: "container", operationId: nested }),
        { type: "setAdd", address: nested, value: text("a") },
      ],
    );
    const engine = engineOf(seeded);
    const onNested: Requirement = { ...member(text("a"), inNested), address: nested };
    expect(holds(engine, "set", [candidate(onNested)])).toBe(true);
    expect(holds(engine, "set", [candidate(member(text("a"), inNested))])).toBe(false);
    expect(holds(engine, "set", [candidate(member(text("a"), null))])).toBe(true);
  });

  test("a set selector on a map, or a key selector on a set, refuses", () => {
    const onKey: Requirement = {
      address: null,
      selector: { kind: "map", key: "a" },
      holds: "operation",
      operation: A,
    };
    expect(holds(engineOf(base), "set", [candidate(onKey)])).toBe(false);
    const map = frame(
      ACTOR,
      0n,
      [],
      [{ type: "mapAssign", address: null, key: new TextEncoder().encode("a"), value: text("x") }],
    );
    expect(holds(engineOf(map), "doc", [candidate(member(text("a"), null))])).toBe(false);
  });

  describe("distinct canonical values are distinct slots", () => {
    const one: MergeValue = { kind: "bigint", value: 1n };
    const oneFloat: MergeValue = { kind: "number", bits: 0x3ff0_0000_0000_0000n };
    const joined: MergeValue = {
      kind: "object",
      entries: [{ key: "x", value: text("1,y=string:2") }],
    };
    const split: MergeValue = {
      kind: "object",
      entries: [
        { key: "x", value: text("1") },
        { key: "y", value: text("2") },
      ],
    };
    const cases: readonly [string, MergeValue, MergeValue][] = [
      ["integer one and float one", one, oneFloat],
      ["a string and the string with a trailing space", text("a"), text("a ")],
      ["objects whose flattened text coincides", joined, split],
    ];

    test.each(cases)("%s", (_name, held, other) => {
      const seeded = frame(ACTOR, 0n, [], [add(held)]);
      const engine = engineOf(seeded);
      expect(holds(engine, "set", [candidate(member(held, A))])).toBe(true);
      expect(holds(engine, "set", [candidate(member(other, null))])).toBe(true);
      expect(holds(engine, "set", [candidate(member(other, A))])).toBe(false);
    });

    test("objects whose flattened text coincides materialize as two members", () => {
      const engine = engineOf(frame(ACTOR, 0n, [], [add(joined), add(split)]));
      expect(engine.materialize("set")).toHaveLength(2);
    });
  });
});
