import * as hegel from "@hegeldev/hegel";
import { expect, test, vi } from "vitest";

import { FieldEngine } from "../../../src/component/merge/engine";
import { Witness } from "../../../src/merge/clock";
import { Frame } from "../../../src/merge/frame";
import { delivery, settings, type Kind } from "../../testkit/merge/history";
import { placement } from "../../testkit/merge/placement";

const counted = vi.hoisted(() => ({ hashes: 0 }));

vi.mock("../../../src/merge/hash", async (importOriginal) => {
  const original = await importOriginal<typeof import("../../../src/merge/hash")>();
  return {
    ...original,
    sha256Sync: (bytes: Uint8Array) => {
      counted.hashes += 1;
      return original.sha256Sync(bytes);
    },
  };
});

const buffer = (bytes: Uint8Array) => bytes.slice().buffer;

/** `frames` delivered one at a time: the code each refusal names, and the field they leave. */
function delivered(kind: Kind, frames: readonly Uint8Array[]) {
  const engine = new FieldEngine(0n);
  const refused: string[] = [];
  for (const frame of frames) {
    try {
      engine.import(buffer(frame), kind);
    } catch (error) {
      refused.push(error instanceof Error ? error.message : String(error));
    }
  }
  return { refused, value: engine.materialize(kind), engine };
}

/**
 * A witness is not part of a group: the same drawn history, every frame described against the
 * empty base instead of the base its author chose, delivered in the same drawn order, places and
 * refuses the same groups and reads the same, and the field holds the same group identities.
 */
test("re-basing every witness changes no verdict, value or identity", () => {
  let cases = 0;
  hegel.test((tc) => {
    const { kind, frames } = delivery(tc);
    const decoded = frames.map((frame) => Frame.decode(frame));
    const contexts = new Map(
      placement(decoded).map(({ frame, context }) => [frame.group.id, context]),
    );
    const rebased = decoded.map((frame) => {
      const context = contexts.get(frame.group.id);
      if (context === undefined) return frame.bytes;
      return new Frame(
        {
          groupId: frame.groupId,
          epoch: frame.epoch,
          authorContextRoot: Uint8Array.from(Buffer.from(frame.root, "hex")),
          lineage: frame.lineage,
          witness: Witness.full(context.leaves),
          requirements: frame.requirements,
        },
        frame.operations,
      ).bytes;
    });
    const original = delivered(kind, frames);
    const full = delivered(kind, rebased);
    expect(full.refused).toEqual(original.refused);
    expect(full.value).toEqual(original.value);
    expect(full.engine.groupHeights().map(({ known }) => known.digest)).toEqual(
      original.engine.groupHeights().map(({ known }) => known.digest),
    );
    cases += 1;
  }, settings(60));
  expect(cases).toBeGreaterThan(0);
});

const actor = (index: number): Uint8Array => {
  const bytes = new Uint8Array(16);
  const view = new DataView(bytes.buffer);
  view.setUint32(0, Math.imul(index + 1, 0x9e3779b1) >>> 0, false);
  bytes[0] = (bytes[0] ?? 0) | 1;
  view.setUint32(12, index + 1, false);
  return bytes;
};

/**
 * `writers` actors each write once, each having seen every write before it, then one more writes
 * `run` groups: per group, the frame's bytes and the hashes authoring it and a receiver admitting
 * it spend.
 */
function churn(writers: number, run: number) {
  const device = new FieldEngine(0n);
  const receiver = new FieldEngine(0n);
  const write = (who: Uint8Array) => {
    const frame = device.authored(who, [
      {
        type: "mapAssign",
        address: null,
        key: new TextEncoder().encode("k"),
        value: { kind: "null" },
      },
    ]);
    device.import(buffer(frame.bytes), "doc");
    return frame;
  };
  for (let index = 0; index < writers; index += 1) {
    receiver.import(buffer(write(actor(index)).bytes), "doc");
  }
  const active = actor(writers);
  let bytes = 0;
  let authoring = 0;
  let receiving = 0;
  for (let index = 0; index < run; index += 1) {
    counted.hashes = 0;
    const frame = write(active);
    authoring += counted.hashes;
    bytes += frame.bytes.length;
    counted.hashes = 0;
    receiver.import(buffer(frame.bytes), "doc");
    receiving += counted.hashes;
  }
  return { bytes: bytes / run, authoring: authoring / run, receiving: receiving / run };
}

test("a group's cost does not grow with the field's writers or its history", () => {
  const narrow = churn(100, 20);
  const wide = churn(1_000, 20);
  const long = churn(100, 200);
  console.info(`writers 100: ${JSON.stringify(narrow)}; 1,000: ${JSON.stringify(wide)}`);
  expect(wide.bytes).toBe(narrow.bytes);
  expect(long.bytes).toBe(narrow.bytes);
  // A path grows with log2 of the writers; nothing else may.
  expect(wide.receiving).toBeLessThanOrEqual(narrow.receiving * 2);
  expect(wide.authoring).toBeLessThanOrEqual(narrow.authoring * 2);
  expect(long.receiving).toBeLessThanOrEqual(narrow.receiving + 2);
}, 120_000);
