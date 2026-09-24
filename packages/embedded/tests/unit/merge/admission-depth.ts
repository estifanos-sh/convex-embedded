import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import type { Frame } from "../../../src/merge/frame";
import type { AuthoredOperation } from "../../../src/merge/operation";
import { ACTOR, frame, ladder, operationId } from "../../testkit/merge/requirement";

const encoder = new TextEncoder();

const verdict = (engine: FieldEngine, frames: readonly Frame[]) => {
  const judged = engine.admit("doc", frames);
  return "refused" in judged ? judged.refused : "deferred" in judged ? "deferred" : "admitted";
};

describe("a field value stays within a Convex value's nesting", () => {
  test.each([
    [14, "admitted"],
    [15, "admitted"],
    [16, "limitExceeded"],
    [63, "limitExceeded"],
  ] as const)("a group nesting %i maps below the root is %s", (levels, expected) => {
    expect(verdict(new FieldEngine(0n), [ladder(levels)])).toBe(expected);
  });

  test("an object assigned into the deepest map may not nest past the bound", () => {
    const engine = new FieldEngine(0n);
    const chain = ladder(15);
    engine.import(chain.bytes.slice().buffer, "doc");
    const deepest = operationId(ACTOR, 0n, 28);
    const write = (value: Extract<AuthoredOperation, { type: "mapAssign" }>["value"]) =>
      frame(
        ACTOR,
        1n,
        [{ actor: ACTOR, counter: 0n, height: 1n }],
        [{ type: "mapAssign", address: deepest, key: encoder.encode("leaf"), value }],
      );
    expect(verdict(engine, [write({ kind: "string", value: "flat" })])).toBe("admitted");
    expect(verdict(engine, [write({ kind: "object", entries: [] })])).toBe("limitExceeded");
  });

  test("a later group learns a container's depth from the group that created it", () => {
    const engine = new FieldEngine(0n);
    engine.import(ladder(15).bytes.slice().buffer, "doc");
    const deepest = operationId(ACTOR, 0n, 28);
    const nested = frame(
      ACTOR,
      1n,
      [{ actor: ACTOR, counter: 0n, height: 1n }],
      [
        { type: "containerCreate", kind: 3 },
        {
          type: "mapAssign",
          address: deepest,
          key: encoder.encode("n"),
          value: { kind: "container", operationId: operationId(ACTOR, 1n, 0) },
        },
      ],
    );
    expect(verdict(engine, [nested])).toBe("limitExceeded");
  });
});
