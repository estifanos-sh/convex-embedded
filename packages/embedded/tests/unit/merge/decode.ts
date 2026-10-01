import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { afterEach, expect, test, vi } from "vitest";

import { ByteReader } from "../../../src/merge/bytes";
import { Frame } from "../../../src/merge/frame";
import type { AuthoredOperation } from "../../../src/merge/operation";
import type { MergeValue } from "../../../src/merge/value";
import { settings } from "../../testkit/merge/history";
import { ACTOR, frame, operationId } from "../../testkit/merge/requirement";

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
 * Decoding a frame costs its size: it visits no byte twice, and a group ten times larger, by its
 * containers and its plain assignments alike, steps ten times the iterations. Each container's owner is found among the group's publications in one
 * walk, never one walk of the group per container.
 */
test("decoding a drawn frame costs ten times the work at ten times the frame", () => {
  hegel.test((tc) => {
    const pairs = tc.draw(gs.integers({ minValue: 0, maxValue: 12 }));
    const fill = tc.draw(gs.integers({ minValue: pairs === 0 ? 1 : 0, maxValue: 24 - 2 * pairs }));
    const nesting = tc.draw(gs.integers({ minValue: 0, maxValue: 3 }));
    const width = tc.draw(gs.integers({ minValue: 0, maxValue: 64 }));
    const small = group(pairs, fill, nesting, width);
    const large = group(pairs * 10, fill * 10, nesting, width);
    const one = decoded(small);
    const ten = decoded(large);
    expect(ten.frame.operations).toHaveLength(one.frame.operations.length * 10);
    const owned = ten.frame.group.operations.filter(
      (operation) =>
        operation.type === "containerCreate" && operation.owner.operationId !== operation.id,
    );
    expect(owned).toHaveLength(pairs * 10);
    expect(one.bytes).toBeLessThanOrEqual(small.length);
    expect(ten.bytes).toBeLessThanOrEqual(large.length);
    expect(ten.steps).toBeLessThanOrEqual(one.steps * 10 + 16);
  }, settings(24));
});
