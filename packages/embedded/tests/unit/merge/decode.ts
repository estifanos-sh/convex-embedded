import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, expect, test, vi } from "vitest";

import { ByteReader } from "../../../src/merge/bytes";
import { Frame } from "../../../src/merge/frame";
import type { AuthoredOperation } from "../../../src/merge/operation";
import type { MergeValue } from "../../../src/merge/value";
import { settings } from "../../testkit/merge/history";
import { ACTOR, frame, operationId } from "../../testkit/merge/group";
import { Scaling } from "../../testkit/scaling";

const encoder = new TextEncoder();
const iterator = Object.getPrototypeOf([][Symbol.iterator]()) as { next(): unknown };
const step = iterator.next;

afterEach(() => {
  iterator.next = step;
  vi.restoreAllMocks();
});

/**
 * What one decode spends: the bytes its reader visits, and every step of every array iteration it
 * makes, counted by patching the array iterator every `for…of` over an array steps through.
 */
function decoded(bytes: Uint8Array): { bytes: number; steps: number; frame: Frame } {
  let visited = 0;
  let steps = 0;
  const byte = ByteReader.prototype.byte;
  const take = ByteReader.prototype.take;
  vi.spyOn(ByteReader.prototype, "byte").mockImplementation(function (this: ByteReader) {
    visited += 1;
    return byte.call(this);
  });
  vi.spyOn(ByteReader.prototype, "take").mockImplementation(function (
    this: ByteReader,
    count: number,
  ) {
    visited += count;
    return take.call(this, count);
  });
  iterator.next = function (this: unknown) {
    steps += 1;
    return Reflect.apply(step, this, []);
  };
  try {
    const frame = Frame.decode(bytes);
    return { bytes: visited, steps, frame };
  } finally {
    iterator.next = step;
    vi.restoreAllMocks();
  }
}

/**
 * A group of `pairs` containers, each created and published under its own root key, nested in a
 * drawn value, and `fill` plain assignments beside them.
 */
function group(pairs: number, fill: number, nesting: number, width: number): Uint8Array {
  const operations: AuthoredOperation[] = [];
  for (let pair = 0; pair < pairs; pair += 1) {
    const create = operations.length;
    operations.push({ type: "containerCreate", kind: 3 });
    let value: MergeValue = { kind: "container", operationId: operationId(ACTOR, 0n, create) };
    for (let level = 0; level < nesting; level += 1) value = { kind: "array", items: [value] };
    operations.push({ type: "mapAssign", address: null, key: encoder.encode(`c${pair}`), value });
  }
  for (let at = 0; at < fill; at += 1) {
    operations.push({
      type: "mapAssign",
      address: null,
      key: encoder.encode(`k${at}`),
      value: { kind: "string", value: "v".repeat(width) },
    });
  }
  return frame(ACTOR, 0n, [], operations).bytes;
}

/**
 * Decoding a frame costs its size: it visits no byte twice, and its iterations grow in proportion
 * to its containers and its plain assignments alike. Each container's owner is found among the
 * group's publications in one walk, never one walk of the group per container.
 */
test("decoding a drawn frame costs work linear in the frame as it scales", async () => {
  // Any one dimension ten times larger stays within a group's 256 operations.
  const scaling = new Scaling([Scaling.linear("pairs", 0, 12), Scaling.linear("fill", 1, 12)], {
    slack: { steps: 16 },
  });
  await hegel.testAsync(async (tc) => {
    const nesting = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
    const width = tc.draw(gs.integers({ minValue: 0, maxValue: 64 }));
    await scaling.check(tc, (shape) => {
      const pairs = shape["pairs"] ?? 0;
      const fill = shape["fill"] ?? 0;
      const bytes = group(pairs, fill, nesting, width);
      const decoding = decoded(bytes);
      expect(decoding.frame.operations).toHaveLength(2 * pairs + fill);
      const owned = decoding.frame.group.operations.filter(
        (operation) =>
          operation.type === "containerCreate" && operation.owner.operationId !== operation.id,
      );
      expect(owned).toHaveLength(pairs);
      expect(decoding.bytes).toBeLessThanOrEqual(bytes.length);
      return { steps: decoding.steps };
    });
  }, settings(24));
});

/**
 * A retraction's runs are bounded only by the scalars they name, the 65,536 one insertion may
 * write: a selection typed a character at a time is retracted in one operation whatever its
 * runs, and decoding it visits each byte once and steps in proportion to its runs.
 */
test("a retraction of many runs decodes linearly as it scales", async () => {
  await new Scaling([Scaling.linear("runs", 500, 1_000)], { slack: { steps: 16 } }).run(
    4,
    (shape) => {
      const runs = shape["runs"] ?? 0;
      const scalarIds = Array.from({ length: runs }, (_, at) => {
        const scalar = new Uint8Array(28).fill(0x33, 0, 16);
        new DataView(scalar.buffer).setBigUint64(16, BigInt(at));
        return scalar;
      });
      const bytes = frame(ACTOR, 0n, [], [{ type: "textRetract", address: null, scalarIds }]).bytes;
      const decoding = decoded(bytes);
      const [retract] = decoding.frame.operations;
      expect(retract?.type === "textRetract" ? retract.scalarIds.length : 0).toBe(runs);
      expect(decoding.bytes).toBeLessThanOrEqual(bytes.length);
      return { steps: decoding.steps };
    },
  );
});
