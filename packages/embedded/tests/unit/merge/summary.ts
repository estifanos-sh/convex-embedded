import { describe, expect, test } from "vitest";

import { Checkpoint, Frame } from "../../../src/merge/frame";
import { concat, hex } from "../../../src/merge/identity";
import { Summary } from "../../../src/merge/summary";
import {
  ACTOR,
  OTHER,
  engineOf,
  frame,
  groupId,
  operationId,
} from "../../testkit/merge/requirement";

const encoder = new TextEncoder();
const buffer = (bytes: Uint8Array): ArrayBuffer => bytes.slice().buffer;
const text = (value: string) => ({ kind: "string", value }) as const;

const assign = (key: string, value: string, address: Uint8Array | null = null) =>
  ({ type: "mapAssign", address, key: encoder.encode(key), value: text(value) }) as const;

const seedLeaf = [{ actor: ACTOR, counter: 0n, height: 1n }];

/** A materialized container id, `actor:counter:ordinal`, as the summary's opaque spelling. */
const opaque = (id: string): string => {
  const [actor = "", counter = "0", ordinal = "0"] = id.split(":");
  const tail = new Uint8Array(9);
  new DataView(tail.buffer).setBigUint64(0, BigInt(counter), false);
  tail[8] = Number(ordinal);
  return actor + hex(tail);
};

/** A group that creates a text container, publishes it under `body`, and writes into it. */
const nested = frame(
  ACTOR,
  0n,
  [],
  [
    { type: "containerCreate", kind: 5 },
    {
      type: "mapAssign",
      address: null,
      key: encoder.encode("body"),
      value: { kind: "container", operationId: operationId(ACTOR, 0n, 0) },
    },
    {
      type: "textInsert",
      address: operationId(ACTOR, 0n, 0),
      after: null,
      text: encoder.encode("héllo"),
    },
  ],
);

describe("a summary is what admission would apply", () => {
  test("names every container the update addresses, with the kind its operations imply", () => {
    const summary = Summary.decode(buffer(nested.bytes));
    expect(summary?.containers).toEqual([
      { container: "", kind: "map", created: false },
      { container: hex(operationId(ACTOR, 0n, 0)), kind: "text", created: true },
    ]);
    expect(summary?.operations).toEqual([
      { type: "containerCreate", count: 1 },
      { type: "mapAssign", count: 1 },
      { type: "textInsert", count: 1 },
    ]);
    expect(summary?.groups).toBe(1);
    expect(summary?.scalars).toBe(5);
    expect(summary?.bytes).toBe(nested.bytes.length);
    expect(summary?.epoch).toBe(0n);
  });

  test("every container the admitted update changes is one the summary names", () => {
    const edit = frame(OTHER, 0n, seedLeaf, [
      assign("title", "x"),
      {
        type: "textInsert",
        address: operationId(ACTOR, 0n, 0),
        after: null,
        text: encoder.encode("!"),
      },
    ]);
    const before = engineOf(nested).materialized("doc");
    const after = engineOf(nested, edit).materialized("doc");
    const changed = Object.keys(after.table).filter(
      (id) => JSON.stringify(after.table[id]) !== JSON.stringify(before.table[id]),
    );
    const named = new Set(
      Summary.decode(buffer(edit.bytes))?.containers.map(({ container }) => container),
    );
    expect(changed.length).toBeGreaterThan(0);
    for (const id of changed) {
      expect(named.has(id === "" ? "" : opaque(id))).toBe(true);
    }
  });

  test("names each referenced identity once, by its operation, however many scalars it covers", () => {
    const insert = operationId(ACTOR, 0n, 2);
    const scalar = (offset: number) => concat(insert, Uint8Array.of(0, offset));
    const retract = frame(OTHER, 0n, seedLeaf, [
      {
        type: "textRetract",
        address: operationId(ACTOR, 0n, 0),
        scalarIds: [scalar(0), scalar(1), scalar(2)],
      },
    ]);
    expect(Summary.decode(buffer(retract.bytes))?.references).toEqual([hex(insert)]);
  });

  test("carries each requirement's container and selector, never its evidence", () => {
    const required = frame(
      OTHER,
      0n,
      seedLeaf,
      [assign("title", "x")],
      [
        {
          address: null,
          selector: { kind: "map", key: "title" },
          holds: "operation",
          operation: null,
        },
      ],
    );
    expect(Summary.decode(buffer(required.bytes))?.requirements).toEqual([
      { container: "", selector: "map" },
    ]);
  });
});

describe("a summary is one value for one update", () => {
  test("decoding the same bytes twice gives equal frozen summaries", () => {
    const first = Summary.decode(buffer(nested.bytes));
    const second = Summary.decode(buffer(nested.bytes));
    expect(first).toEqual(second);
    expect(Object.isFrozen(first)).toBe(true);
    expect(Object.isFrozen(first?.containers)).toBe(true);
    expect(Object.isFrozen(first?.containers[0])).toBe(true);
    expect(Object.isFrozen(first?.operations)).toBe(true);
  });

  test("a re-offered container of frames names what its frames name", () => {
    const edit = frame(OTHER, 0n, seedLeaf, [assign("title", "x")]);
    const container = new Checkpoint([nested, edit]).encode();
    const summary = Summary.decode(buffer(container));
    expect(summary?.groups).toBe(2);
    expect(summary?.operations).toEqual([
      { type: "containerCreate", count: 1 },
      { type: "mapAssign", count: 2 },
      { type: "textInsert", count: 1 },
    ]);
  });
});

describe("a summary refuses what it cannot bound or read", () => {
  test("bytes that are no canonical update give no summary", () => {
    expect(Summary.decode(new ArrayBuffer(0))).toBeUndefined();
    expect(Summary.decode(buffer(Uint8Array.of(0, 0, 0, 9, 1, 2, 3)))).toBeUndefined();
    const truncated = nested.bytes.slice(0, nested.bytes.length - 1);
    expect(Summary.decode(buffer(truncated))).toBeUndefined();
  });

  test("an update mixing epochs gives no summary", () => {
    const later = new Frame(
      {
        groupId: groupId(OTHER, 0n),
        epoch: 1n,
        authorContextRoot: nested.bytes.slice(36, 68),
        authorContext: [],
      },
      [assign("title", "x")],
    );
    expect(Summary.decode(buffer(new Checkpoint([nested, later]).encode()))).toBeUndefined();
  });

  test("more referenced identities than the bound gives no summary", () => {
    const frames = Array.from({ length: Summary.MAX_REFERENCES / 250 + 1 }, (_, index) =>
      frame(
        OTHER,
        BigInt(index),
        [],
        Array.from({ length: 250 }, (_, at) => ({
          type: "sequenceRetract" as const,
          address: null,
          elementId: operationId(ACTOR, BigInt(index), at),
        })),
      ),
    );
    expect(Summary.decode(buffer(new Checkpoint(frames).encode()))).toBeUndefined();
  });
});
