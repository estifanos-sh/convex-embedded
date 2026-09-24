import { describe, expect, test } from "vitest";

import type { ContextLeaf } from "../../../src/merge/clock";
import type { Frame } from "../../../src/merge/frame";
import type { AuthoredOperation } from "../../../src/merge/operation";
import type { Boundary, Requirement } from "../../../src/merge/requirement";
import type { MergeValue } from "../../../src/merge/value";
import { concat } from "../../../src/merge/identity";
import {
  ACTOR,
  engineOf,
  frame,
  groupId,
  HIGH,
  holds,
  LOW,
  operationId,
  OTHER,
  THIRD,
} from "../../testkit/merge/requirement";

const encoder = new TextEncoder();
const text = (value: string): MergeValue => ({ kind: "string", value });
const base = (ordinal: number) => operationId(ACTOR, 0n, ordinal);
const publish = (key: string, container: Uint8Array): AuthoredOperation => ({
  type: "mapAssign",
  address: null,
  key: encoder.encode(key),
  value: { kind: "container", operationId: container },
});
const scalar = (operation: Uint8Array, offset: number) =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));

const LIST = base(0);
const [a, b, c, d] = [base(2), base(3), base(4), base(5)];
const OTHER_LIST = base(6);
const z = base(8);
const TEXT = base(9);
const typed = base(11);
const [ta, tb, tc, td] = [0, 1, 2, 3].map((offset) => scalar(typed, offset));
const MAP = base(12);

const seeded = frame(
  ACTOR,
  0n,
  [],
  [
    { type: "containerCreate", kind: 4 },
    publish("list", LIST),
    { type: "sequenceInsert", address: LIST, after: null, value: text("a") },
    { type: "sequenceInsert", address: LIST, after: a, value: text("b") },
    { type: "sequenceInsert", address: LIST, after: b, value: text("c") },
    { type: "sequenceInsert", address: LIST, after: c, value: text("d") },
    { type: "containerCreate", kind: 4 },
    publish("other", OTHER_LIST),
    { type: "sequenceInsert", address: OTHER_LIST, after: null, value: text("z") },
    { type: "containerCreate", kind: 5 },
    publish("text", TEXT),
    { type: "textInsert", address: TEXT, after: null, text: encoder.encode("abcd") },
    { type: "containerCreate", kind: 3 },
    publish("map", MAP),
  ],
);
const after: ContextLeaf[] = [{ actor: ACTOR, counter: 0n, height: 1n }];
const later = (actor: Uint8Array, counter: bigint): ContextLeaf[] => [
  ...after,
  { actor, counter, height: 2n },
];

const left = (anchor: Uint8Array | "start"): Boundary => ({ affinity: "left", anchor });
const right = (anchor: Uint8Array | "end"): Boundary => ({ affinity: "right", anchor });

const sequenceRange = (
  from: Boundary,
  to: Boundary,
  members: readonly Uint8Array[],
  address: Uint8Array | null = LIST,
): Requirement => ({
  address,
  selector: { kind: "sequenceRange", from, to },
  holds: "members",
  members,
});
const textRange = (from: Boundary, to: Boundary, members: readonly Uint8Array[]): Requirement => ({
  address: TEXT,
  selector: { kind: "textRange", from, to },
  holds: "members",
  members,
});

/** Whether a candidate carrying `requirement` is admitted after `frames`. */
const admitted = (requirement: Requirement, ...frames: readonly Frame[]) =>
  holds(engineOf(seeded, ...frames), "doc", [
    frame(
      THIRD,
      0n,
      after,
      [{ type: "mapAssign", address: MAP, key: encoder.encode("touched"), value: text("t") }],
      [requirement],
    ),
  ]);

const listed = (...frames: readonly Frame[]): string[] => {
  const doc = engineOf(seeded, ...frames).materialize("doc");
  return (doc as { list: string[] }).list;
};

describe("sequence range requirements", () => {
  const inner = sequenceRange(left(a), right(d), [b, c]);

  test("R1: hold only for exactly the observed members in the observed order", () => {
    expect(admitted(inner)).toBe(true);
    expect(admitted(sequenceRange(left(a), right(d), [c, b]))).toBe(false);
    expect(admitted(sequenceRange(left(a), right(d), [b]))).toBe(false);
    expect(admitted(sequenceRange(left(a), right(d), [b, c, d]))).toBe(false);
    expect(admitted(sequenceRange(left("start"), right("end"), [a, b, c, d]))).toBe(true);
  });

  test("R2: an insertion landing between the boundaries refuses", () => {
    const between = frame(OTHER, 0n, after, [
      { type: "sequenceInsert", address: LIST, after: b, value: text("x") },
    ]);
    expect(listed(between)).toEqual(["a", "b", "x", "c", "d"]);
    expect(admitted(inner, between)).toBe(false);
  });

  test("R2/R3: a concurrent insert at a boundary refuses exactly when it lands inside", () => {
    const own = (counter: bigint, ordinal: number) => operationId(ACTOR, counter, ordinal);
    const [list, first] = [own(0n, 0), own(0n, 2)];
    const [second, third, fourth] = [own(1n, 0), own(1n, 1), own(2n, 0)];
    const clock = (counter: bigint): ContextLeaf[] => [
      { actor: ACTOR, counter, height: counter + 1n },
    ];
    const history = [
      frame(
        ACTOR,
        0n,
        [],
        [
          { type: "containerCreate", kind: 4 },
          publish("list", list),
          { type: "sequenceInsert", address: list, after: null, value: text("a") },
        ],
      ),
      frame(ACTOR, 1n, clock(0n), [
        { type: "sequenceInsert", address: list, after: first, value: text("b") },
        { type: "sequenceInsert", address: list, after: second, value: text("c") },
      ]),
      frame(ACTOR, 2n, clock(1n), [
        { type: "sequenceInsert", address: list, after: third, value: text("d") },
      ]),
    ];
    const range = sequenceRange(left(first), right(fourth), [second, third], list);
    const candidate = frame(
      THIRD,
      0n,
      [],
      [{ type: "mapAssign", address: null, key: encoder.encode("touched"), value: text("t") }],
      [range],
    );
    // Each insert is concurrent with the boundary's neighbour, at the same causal height, so the
    // actor decides which side of the neighbour it lands on.
    const outcomes = [LOW, HIGH].flatMap((actor) =>
      [
        { seen: 0n, anchor: first },
        { seen: 1n, anchor: third },
      ].map(({ seen, anchor }) => {
        const concurrent = frame(actor, 0n, clock(seen), [
          { type: "sequenceInsert", address: list, after: anchor, value: text("x") },
        ]);
        const engine = engineOf(...history, concurrent);
        const order = (engine.materialize("doc") as { list: string[] }).list;
        const inside =
          order.indexOf("x") > order.indexOf("a") && order.indexOf("x") < order.indexOf("d");
        expect(holds(engine, "doc", [candidate])).toBe(!inside);
        return inside;
      }),
    );
    expect(new Set(outcomes)).toEqual(new Set([true, false]));
  });

  test("R3: insertions outside either boundary hold", () => {
    const tail = frame(OTHER, 0n, after, [
      { type: "sequenceInsert", address: LIST, after: d, value: text("y") },
    ]);
    const head = frame(HIGH, 0n, after, [
      { type: "sequenceInsert", address: LIST, after: null, value: text("w") },
    ]);
    expect(listed(tail, head)).toEqual(["w", "a", "b", "c", "d", "y"]);
    expect(admitted(inner, tail, head)).toBe(true);
  });

  test("R4: retracting, moving out, moving in, or reordering a member refuses", () => {
    const edits: AuthoredOperation[] = [
      { type: "sequenceRetract", address: LIST, elementId: b },
      { type: "sequenceMove", address: LIST, elementId: b, after: d },
      { type: "sequenceMove", address: LIST, elementId: d, after: b },
      { type: "sequenceMove", address: LIST, elementId: c, after: a },
    ];
    for (const edit of edits) {
      expect(admitted(inner, frame(OTHER, 0n, after, [edit]))).toBe(false);
    }
  });

  test("R5: retracting or moving a boundary's anchor does not move the boundary", () => {
    for (const edit of [
      { type: "sequenceRetract", address: LIST, elementId: a },
      { type: "sequenceRetract", address: LIST, elementId: d },
      { type: "sequenceMove", address: LIST, elementId: d, after: null },
    ] satisfies AuthoredOperation[]) {
      expect(admitted(inner, frame(OTHER, 0n, after, [edit]))).toBe(true);
    }
  });

  test("an empty range between adjacent members is still guarded against phantoms", () => {
    const empty = sequenceRange(left(b), right(c), []);
    expect(admitted(empty)).toBe(true);
    const phantom = frame(OTHER, 0n, after, [
      { type: "sequenceInsert", address: LIST, after: b, value: text("x") },
    ]);
    expect(listed(phantom).join("")).toBe("abxcd");
    expect(admitted(empty, phantom)).toBe(false);
    expect(admitted(sequenceRange(left(b), right(b), []))).toBe(false);
  });

  test("a hidden member leaves the range; a hidden boundary cannot be located", () => {
    const x = operationId(OTHER, 0n, 0);
    const added = frame(OTHER, 0n, after, [
      { type: "sequenceInsert", address: LIST, after: b, value: text("x") },
    ]);
    const hide = frame(OTHER, 1n, later(OTHER, 0n), [
      { type: "groupVisibilityAssign", groupId: groupId(OTHER, 0n), visible: false },
    ]);
    const withX = sequenceRange(left(a), right(d), [b, x, c]);
    expect(admitted(withX, added)).toBe(true);
    expect(admitted(withX, added, hide)).toBe(false);
    expect(admitted(sequenceRange(left(x), right(d), [c]), added)).toBe(true);
    expect(admitted(sequenceRange(left(x), right(d), [c]), added, hide)).toBe(false);
  });

  test("boundaries from another container, a wrong kind, or an unknown anchor refuse", () => {
    expect(admitted(sequenceRange(left(z), right(d), [b, c]))).toBe(false);
    expect(admitted(sequenceRange(left(a), right(z), [b, c]))).toBe(false);
    expect(admitted(sequenceRange(left(a), right(d), [b, c], MAP))).toBe(false);
    expect(admitted(sequenceRange(left(a), right(d), [b, c], TEXT))).toBe(false);
    expect(admitted(sequenceRange(left(operationId(OTHER, 7n, 0)), right(d), [b, c]))).toBe(false);
  });

  test("an inverted range refuses", () => {
    expect(admitted(sequenceRange(left(c), right(b), []))).toBe(false);
  });

  test("edits in another container never refuse it", () => {
    const elsewhere = frame(OTHER, 0n, after, [
      { type: "sequenceInsert", address: OTHER_LIST, after: z, value: text("q") },
      { type: "textInsert", address: TEXT, after: tb, text: encoder.encode("q") },
    ]);
    expect(admitted(inner, elsewhere)).toBe(true);
  });
});

describe("text range requirements", () => {
  const inner = textRange(left(ta), right(td), [tb, tc]);

  test("R1/R7: hold for exactly the observed scalars", () => {
    expect(admitted(inner)).toBe(true);
    expect(admitted(textRange(left(ta), right(td), [tc, tb]))).toBe(false);
    expect(admitted(textRange(left("start"), right("end"), [ta, tb, tc, td]))).toBe(true);
  });

  test("R2: a scalar inserted between the boundaries refuses", () => {
    const typedIn = frame(OTHER, 0n, after, [
      { type: "textInsert", address: TEXT, after: tb, text: encoder.encode("x") },
    ]);
    expect(admitted(inner, typedIn)).toBe(false);
  });

  test("R3: scalars inserted outside either boundary hold", () => {
    const typedOut = frame(OTHER, 0n, after, [
      { type: "textInsert", address: TEXT, after: td, text: encoder.encode("x") },
    ]);
    expect(admitted(inner, typedOut)).toBe(true);
  });

  test("R4/R5: a retracted member refuses; a retracted boundary scalar does not", () => {
    const retract = (scalarIds: Uint8Array[]) =>
      frame(OTHER, 0n, after, [{ type: "textRetract", address: TEXT, scalarIds }]);
    expect(admitted(inner, retract([tc]))).toBe(false);
    expect(admitted(inner, retract([ta]))).toBe(true);
    expect(admitted(inner, retract([td]))).toBe(true);
  });

  test("marks are out of scope", () => {
    const marked = frame(OTHER, 0n, after, [
      {
        type: "textMarkAssign",
        address: TEXT,
        scalarIds: [tb, tc],
        key: encoder.encode("bold"),
        value: { kind: "boolean", value: true },
        affinity: 0,
      },
    ]);
    expect(admitted(inner, marked)).toBe(true);
  });

  test("a sequence range on text and a text range on a sequence refuse", () => {
    expect(admitted(sequenceRange(left(ta), right(td), [tb, tc], TEXT))).toBe(false);
    expect(admitted({ ...textRange(left(ta), right(td), [tb, tc]), address: LIST })).toBe(false);
  });
});
