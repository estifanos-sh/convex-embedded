import { describe, expect, test } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { concat } from "../../../src/merge/identity";
import type { AuthoredOperation } from "../../../src/merge/operation";
import { ACTOR, OTHER, engineOf, frame, operationId } from "../../testkit/merge/requirement";

const encoder = new TextEncoder();
const SEQUENCE = 4;
const scalar = (operation: Uint8Array, offset: number): Uint8Array =>
  concat(operation, Uint8Array.of(offset >> 8, offset & 0xff));
const reference = (operation: Uint8Array) =>
  ({ kind: "container", operationId: operation }) as const;

describe("a hosted field keeps working after a poison group lands", () => {
  const list = operationId(ACTOR, 0n, 0);
  const published = frame(
    ACTOR,
    0n,
    [],
    [
      { type: "containerCreate", kind: SEQUENCE },
      { type: "mapAssign", address: null, key: encoder.encode("list"), value: reference(list) },
    ],
  );
  const cycle = frame(
    ACTOR,
    1n,
    [{ actor: ACTOR, counter: 0n, height: 1n }],
    [{ type: "sequenceInsert", address: list, after: null, value: reference(list) }],
  );
  const later = frame(
    OTHER,
    0n,
    [{ actor: ACTOR, counter: 1n, height: 2n }],
    [
      {
        type: "mapAssign",
        address: null,
        key: encoder.encode("title"),
        value: { kind: "string", value: "kept" },
      },
    ],
  );

  test("a self-republishing insert reads as null, survives a checkpoint, and blocks nothing", () => {
    const engine = engineOf(published, cycle);
    expect(engine.materialize("doc")).toEqual({ list: [null] });
    const snapshot = engine.snapshot();
    if (snapshot === null) throw new Error("a field holding groups has a snapshot");
    const restored = new FieldEngine(0n);
    restored.importCheckpoint(snapshot.slice().buffer, engine.exportClock());
    expect(restored.materialize("doc")).toEqual({ list: [null] });
    restored.import(later.bytes.slice().buffer);
    expect(restored.materialize("doc")).toEqual({ list: [null], title: "kept" });
  });

  const text = operationId(ACTOR, 0n, 0);
  const inserted = frame(
    ACTOR,
    0n,
    [],
    [{ type: "textInsert", address: null, after: null, text: encoder.encode("ABC") }],
  );
  const retracted = frame(
    ACTOR,
    1n,
    [{ actor: ACTOR, counter: 0n, height: 1n }],
    [{ type: "textRetract", address: null, scalarIds: [scalar(text, 1)] }],
  );
  const mark: AuthoredOperation = {
    type: "textMarkAssign",
    address: null,
    scalarIds: [scalar(text, 1)],
    key: encoder.encode("bold"),
    value: { kind: "boolean", value: true },
    affinity: 0b11,
  };
  const marked = frame(ACTOR, 2n, [{ actor: ACTOR, counter: 1n, height: 2n }], [mark]);
  const concurrent = frame(
    OTHER,
    0n,
    [{ actor: ACTOR, counter: 0n, height: 1n }],
    [{ type: "textInsert", address: null, after: scalar(text, 0), text: encoder.encode("x") }],
  );

  test("a mark over a scalar its author retracted is inert and later splices still verify", async () => {
    const engine = engineOf(inserted, retracted, marked, concurrent);
    expect(engine.materialize("text")).toBe("AxC");
    const splice = frame(
      OTHER,
      1n,
      [
        { actor: ACTOR, counter: 2n, height: 3n },
        { actor: OTHER, counter: 0n, height: 2n },
      ],
      [{ type: "textInsert", address: null, after: null, text: encoder.encode("x") }],
    );
    expect(
      await engine.verify(
        {
          kind: "text",
          actorId: "99887766554433221100ffeeddccbbaa",
          intent: { op: "splice", index: 0, delete: 0, insert: "x" },
        },
        splice.bytes.slice().buffer,
      ),
    ).toBe("admitted");
  });
});
