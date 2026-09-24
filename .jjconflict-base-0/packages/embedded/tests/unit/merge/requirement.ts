import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import type { ContextLeaf } from "../../../src/merge/clock";
import { Frame } from "../../../src/merge/frame";
import { unhex } from "../../../src/merge/identity";
import type { Requirement } from "../../../src/merge/requirement";
import { bytesFromHex as bytes } from "../../testkit/bytes";
import {
  ACTOR,
  engineOf,
  frame,
  groupId,
  HIGH,
  holds,
  LOW,
  operationId,
  oracle,
  OTHER,
  refusal,
  THIRD,
} from "../../testkit/merge/requirement";
import { at } from "../../testkit/value";

const encoder = new TextEncoder();

const assign = (key: string, value: string, address: Uint8Array | null = null) =>
  ({
    type: "mapAssign",
    address,
    key: encoder.encode(key),
    value: { kind: "string", value },
  }) as const;

const retract = (key: string) =>
  ({ type: "mapRetract", address: null, key: encoder.encode(key) }) as const;

const onKey = (key: string, operation: Uint8Array | null): Requirement => ({
  address: null,
  selector: { kind: "map", key },
  holds: "operation",
  operation,
});

const A = operationId(ACTOR, 0n, 0);
const base = frame(ACTOR, 0n, [], [assign("fill", "red"), assign("stroke", "1")]);
const afterBase: ContextLeaf[] = [{ actor: ACTOR, counter: 0n, height: 1n }];

describe("requirement records", () => {
  const requirement = onKey("fill", A);
  const carrying = frame(THIRD, 0n, afterBase, [assign("fill", "blue")], [requirement]);

  test("round-trip byte-identically and stay out of the merged operations", () => {
    const decoded = Frame.decode(carrying.bytes);
    expect(decoded.bytes).toEqual(carrying.bytes);
    expect(decoded.requirements).toEqual([requirement]);
    expect(decoded.operations).toHaveLength(1);
    expect(decoded.group.operations).toHaveLength(1);
    const header = {
      groupId: decoded.groupId,
      epoch: decoded.epoch,
      authorContextRoot: unhex(decoded.root),
      authorContext: decoded.context.leaves,
      requirements: decoded.requirements,
    };
    expect(new Frame(header, decoded.operations).bytes).toEqual(carrying.bytes);
    expect(Frame.decode(decoded.rekey(3n).bytes).requirements).toEqual([requirement]);
  });

  test.each(oracle())("agrees with the oracle: $name", ({ frameHex, expected }) => {
    const source = bytes(frameHex);
    if (expected.status === "invalid") {
      expect(refusal(() => Frame.decode(source))).toBe(expected.error);
      return;
    }
    const decoded = Frame.decode(source);
    expect(decoded.operations).toHaveLength(expected.contributions);
    const header = {
      groupId: decoded.groupId,
      epoch: decoded.epoch,
      authorContextRoot: unhex(decoded.root),
      authorContext: decoded.context.leaves,
      requirements: decoded.requirements,
    };
    expect(new Frame(header, decoded.operations).bytes).toEqual(source);
  });
});

describe("requirement admission", () => {
  test("holds while the observed operation still holds the key", () => {
    const candidate = frame(THIRD, 0n, afterBase, [assign("fill", "blue")], [onKey("fill", A)]);
    expect(holds(engineOf(base), "doc", [candidate])).toBe(true);
  });

  test("refuses identity ABA: the same value returned under another operation", () => {
    const removed = frame(OTHER, 0n, afterBase, [retract("fill")]);
    const restored = frame(
      OTHER,
      1n,
      [...afterBase, { actor: OTHER, counter: 0n, height: 2n }],
      [assign("fill", "red")],
    );
    const engine = engineOf(base, removed, restored);
    expect(engine.materialize("doc")).toEqual(engineOf(base).materialize("doc"));
    const candidate = frame(THIRD, 0n, afterBase, [assign("fill", "blue")], [onKey("fill", A)]);
    expect(holds(engine, "doc", [candidate])).toBe(false);
  });

  test("does not serialize an unrelated key a foreign actor edited since", () => {
    const unrelated = frame(OTHER, 0n, afterBase, [assign("stroke", "2")]);
    const candidate = frame(THIRD, 0n, afterBase, [assign("fill", "blue")], [onKey("fill", A)]);
    expect(holds(engineOf(base, unrelated), "doc", [candidate])).toBe(true);
  });

  test("holds absent evidence only while the key is absent", () => {
    const engine = engineOf(base);
    const absent = frame(THIRD, 0n, afterBase, [assign("width", "3")], [onKey("width", null)]);
    const present = frame(THIRD, 0n, afterBase, [assign("fill", "blue")], [onKey("fill", null)]);
    expect(holds(engine, "doc", [absent])).toBe(true);
    expect(holds(engine, "doc", [present])).toBe(false);
  });

  test("judges a group before its own operations and after the update's earlier groups", () => {
    const first = frame(THIRD, 0n, afterBase, [assign("fill", "green")], [onKey("fill", A)]);
    const second = frame(
      THIRD,
      1n,
      [...afterBase, { actor: THIRD, counter: 0n, height: 2n }],
      [assign("stroke", "4")],
      [onKey("fill", operationId(THIRD, 0n, 0))],
    );
    expect(holds(engineOf(base), "doc", [first, second])).toBe(true);
    const stale = frame(
      THIRD,
      1n,
      [...afterBase, { actor: THIRD, counter: 0n, height: 2n }],
      [assign("stroke", "4")],
      [onKey("fill", A)],
    );
    expect(holds(engineOf(base), "doc", [first, stale])).toBe(false);
  });

  describe("on a cell", () => {
    const cell = operationId(ACTOR, 0n, 0);
    const seeded = frame(
      ACTOR,
      0n,
      [],
      [
        { type: "containerCreate", kind: 0 },
        {
          type: "mapAssign",
          address: null,
          key: encoder.encode("shape"),
          value: { kind: "container", operationId: cell },
        },
        { type: "cellAssign", address: cell, value: { kind: "string", value: "circle" } },
      ],
    );
    const onCell = (operation: Uint8Array | null): Requirement => ({
      address: cell,
      selector: { kind: "cell" },
      holds: "operation",
      operation,
    });
    const write = {
      type: "cellAssign",
      address: cell,
      value: { kind: "string", value: "square" },
    } as const;

    test("holds while the observed assignment still holds the cell", () => {
      const candidate = frame(THIRD, 0n, afterBase, [write], [onCell(operationId(ACTOR, 0n, 2))]);
      expect(holds(engineOf(seeded), "doc", [candidate])).toBe(true);
    });

    test("refuses once another assignment holds it", () => {
      const moved = frame(OTHER, 0n, afterBase, [
        { type: "cellAssign", address: cell, value: { kind: "string", value: "circle" } },
      ]);
      const candidate = frame(THIRD, 0n, afterBase, [write], [onCell(operationId(ACTOR, 0n, 2))]);
      expect(holds(engineOf(seeded, moved), "doc", [candidate])).toBe(false);
    });

    test("refuses a selection that does not fit the container's kind", () => {
      const candidate = frame(
        THIRD,
        0n,
        afterBase,
        [write],
        [
          {
            address: cell,
            selector: { kind: "map", key: "x" },
            holds: "operation",
            operation: null,
          },
        ],
      );
      expect(holds(engineOf(seeded), "doc", [candidate])).toBe(false);
    });
  });
});

describe("requirement laws under attack", () => {
  const candidate = (evidence: Uint8Array | null) =>
    frame(THIRD, 0n, afterBase, [assign("stroke", "9")], [onKey("fill", evidence)]);

  test("a concurrent write that loses the key leaves the requirement holding", () => {
    const outcomes = [LOW, HIGH].map((actor) => {
      const engine = engineOf(base, frame(actor, 0n, [], [assign("fill", "green")]));
      const kept = at(engine.materialize("doc"), "fill") === "red";
      expect(holds(engine, "doc", [candidate(A)])).toBe(kept);
      return kept;
    });
    expect(new Set(outcomes)).toEqual(new Set([true, false]));
  });

  test("a hidden winner does not hold; the visible fallback does", () => {
    const B = operationId(OTHER, 0n, 0);
    const won = frame(OTHER, 0n, afterBase, [assign("fill", "green")]);
    const hidden = frame(
      OTHER,
      1n,
      [...afterBase, { actor: OTHER, counter: 0n, height: 2n }],
      [{ type: "groupVisibilityAssign", groupId: groupId(OTHER, 0n), visible: false }],
    );
    expect(holds(engineOf(base, won), "doc", [candidate(B)])).toBe(true);
    const engine = engineOf(base, won, hidden);
    expect(at(engine.materialize("doc"), "fill")).toBe("red");
    expect(holds(engine, "doc", [candidate(B)])).toBe(false);
    expect(holds(engine, "doc", [candidate(A)])).toBe(true);
  });

  test("an accepted group survives any delivery order after its requirement stops holding", () => {
    const accepted = candidate(A);
    const changed = frame(OTHER, 0n, afterBase, [assign("fill", "green")]);
    expect(holds(engineOf(base), "doc", [accepted])).toBe(true);
    expect(holds(engineOf(base, changed), "doc", [accepted])).toBe(false);
    const forward = engineOf(base, accepted, changed).materialize("doc");
    const reversed = engineOf(base, changed, accepted).materialize("doc");
    expect(forward).toEqual(reversed);
    expect(at(forward, "stroke")).toBe("9");
  });

  test("slots are exact UTF-8 keys: a visually equal key is another slot", () => {
    const composed = "\u00e9";
    const decomposed = "e\u0301";
    const seeded = frame(ACTOR, 0n, [], [assign(composed, "x")]);
    const other = frame(OTHER, 0n, afterBase, [assign(decomposed, "y")]);
    const onComposed = frame(
      THIRD,
      0n,
      afterBase,
      [assign("stroke", "9")],
      [onKey(composed, operationId(ACTOR, 0n, 0))],
    );
    expect(holds(engineOf(seeded, other), "doc", [onComposed])).toBe(true);
  });
});

describe("sequence element requirements", () => {
  const list = operationId(ACTOR, 0n, 0);
  const a = operationId(ACTOR, 0n, 2);
  const b = operationId(ACTOR, 0n, 3);
  const seeded = frame(
    ACTOR,
    0n,
    [],
    [
      { type: "containerCreate", kind: 4 },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("list"),
        value: { kind: "container", operationId: list },
      },
      { type: "sequenceInsert", address: list, after: null, value: { kind: "string", value: "a" } },
      { type: "sequenceInsert", address: list, after: a, value: { kind: "string", value: "b" } },
    ],
  );
  const afterSeed: ContextLeaf[] = [{ actor: ACTOR, counter: 0n, height: 1n }];
  const onElement = (element: Uint8Array, placement: Uint8Array | null): Requirement => ({
    address: list,
    selector: { kind: "element", element },
    holds: "operation",
    operation: placement,
  });
  const guarded = (...requirements: Requirement[]) =>
    frame(THIRD, 0n, afterSeed, [assign("stroke", "9")], requirements);
  const move = (
    actor: Uint8Array,
    counter: bigint,
    seen: ContextLeaf[],
    after: Uint8Array | null,
  ) => frame(actor, counter, seen, [{ type: "sequenceMove", address: list, elementId: b, after }]);
  const order = (engine: FieldEngine) => at(engine.materialize("doc"), "list");

  test("holds on the placement a read reports and refuses any other", () => {
    const engine = engineOf(seeded);
    expect(holds(engine, "doc", [guarded(onElement(b, b))])).toBe(true);
    expect(holds(engine, "doc", [guarded(onElement(b, a))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(b, null))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(operationId(OTHER, 9n, 0), null))])).toBe(true);
  });

  test("refuses a move away and back to the same neighbours", () => {
    const away = move(OTHER, 0n, afterSeed, null);
    const back = move(OTHER, 1n, [...afterSeed, { actor: OTHER, counter: 0n, height: 2n }], a);
    const engine = engineOf(seeded, away, back);
    expect(order(engine)).toEqual(order(engineOf(seeded)));
    expect(holds(engine, "doc", [guarded(onElement(b, b))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(b, operationId(OTHER, 1n, 0)))])).toBe(true);
  });

  test("a concurrent move that loses the element leaves the requirement holding", () => {
    const observed = move(OTHER, 0n, afterSeed, null);
    const M1 = operationId(OTHER, 0n, 0);
    const outcomes = [LOW, HIGH].map((actor) => {
      const engine = engineOf(seeded, observed, move(actor, 0n, afterSeed, a));
      const kept = at(order(engine), 0) === "b";
      expect(holds(engine, "doc", [guarded(onElement(b, M1))])).toBe(kept);
      return kept;
    });
    expect(new Set(outcomes)).toEqual(new Set([true, false]));
  });

  test("inserts around the element shift its index but not the requirement", () => {
    const around = frame(OTHER, 0n, afterSeed, [
      { type: "sequenceInsert", address: list, after: null, value: { kind: "string", value: "x" } },
      { type: "sequenceInsert", address: list, after: a, value: { kind: "string", value: "y" } },
      { type: "sequenceInsert", address: list, after: b, value: { kind: "string", value: "z" } },
    ]);
    const engine = engineOf(seeded, around);
    expect(order(engine)).not.toEqual(order(engineOf(seeded)));
    expect(holds(engine, "doc", [guarded(onElement(b, b))])).toBe(true);
  });

  test("retracting the element refuses its placement and holds its absence", () => {
    const gone = frame(OTHER, 0n, afterSeed, [
      { type: "sequenceRetract", address: list, elementId: b },
    ]);
    const engine = engineOf(seeded, gone);
    expect(holds(engine, "doc", [guarded(onElement(b, b))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(b, null))])).toBe(true);
  });

  test("other elements moving or leaving do not touch it", () => {
    const others = frame(OTHER, 0n, afterSeed, [
      { type: "sequenceMove", address: list, elementId: a, after: b },
      { type: "sequenceRetract", address: list, elementId: a },
    ]);
    expect(holds(engineOf(seeded, others), "doc", [guarded(onElement(b, b))])).toBe(true);
  });

  test("a hidden placement does not hold; the visible fallback does", () => {
    const moved = move(OTHER, 0n, afterSeed, null);
    const hidden = frame(
      OTHER,
      1n,
      [...afterSeed, { actor: OTHER, counter: 0n, height: 2n }],
      [{ type: "groupVisibilityAssign", groupId: groupId(OTHER, 0n), visible: false }],
    );
    const M = operationId(OTHER, 0n, 0);
    expect(holds(engineOf(seeded, moved), "doc", [guarded(onElement(b, M))])).toBe(true);
    const engine = engineOf(seeded, moved, hidden);
    expect(holds(engine, "doc", [guarded(onElement(b, M))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(b, b))])).toBe(true);
  });

  test("an element of another sequence never holds here, not even as absent", () => {
    const other = operationId(OTHER, 0n, 0);
    const foreign = operationId(OTHER, 0n, 2);
    const second = frame(OTHER, 0n, afterSeed, [
      { type: "containerCreate", kind: 4 },
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("other"),
        value: { kind: "container", operationId: other },
      },
      {
        type: "sequenceInsert",
        address: other,
        after: null,
        value: { kind: "string", value: "f" },
      },
    ]);
    const engine = engineOf(seeded, second);
    expect(holds(engine, "doc", [guarded(onElement(foreign, null))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(foreign, foreign))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(b, null))])).toBe(false);
    expect(holds(engine, "doc", [guarded(onElement(operationId(THIRD, 7n, 0), null))])).toBe(true);
  });

  test("evidence naming an operation that places nothing refuses", () => {
    const assignment = operationId(ACTOR, 0n, 1);
    expect(holds(engineOf(seeded), "doc", [guarded(onElement(b, assignment))])).toBe(false);
  });

  test("an element selection on the wrong kind refuses, and a cell selection on a sequence", () => {
    const engine = engineOf(seeded);
    const onRoot: Requirement = {
      address: null,
      selector: { kind: "element", element: b },
      holds: "operation",
      operation: b,
    };
    const cellOnList: Requirement = {
      address: list,
      selector: { kind: "cell" },
      holds: "operation",
      operation: null,
    };
    expect(holds(engine, "doc", [guarded(onRoot)])).toBe(false);
    expect(holds(engine, "doc", [guarded(cellOnList)])).toBe(false);
  });
});
