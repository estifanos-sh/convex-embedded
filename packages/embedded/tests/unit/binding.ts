import * as hegel from "@hegeldev/hegel";
import * as gs from "@hegeldev/hegel/generators";
import { expect, test } from "vitest";

import { Codec, type Types } from "../../src/storage/call";
import { Reader } from "../../src/storage/reader";
import { Writer } from "../../src/storage/writer";
import { DRAW } from "../testkit/binding";
import { settings } from "../testkit/merge/history";

const NAMES = Object.keys(DRAW) as (keyof Types)[];

/** Any drawn value of any declared type, with its encoding. */
function drawn(tc: hegel.TestCase): { name: keyof Types; value: unknown; bytes: Uint8Array } {
  const name = tc.draw(gs.sampledFrom(NAMES));
  const value = DRAW[name](tc);
  return { name, value, bytes: Codec.encode(name, value as never) };
}

test("every drawn value of every declared type round-trips through its one encoding", () => {
  hegel.test((tc) => {
    const { name, value, bytes } = drawn(tc);
    const read = Codec.decode(name, bytes);
    expect(read).toEqual(value);
    expect(Codec.encode(name, read as never)).toEqual(bytes);
  }, settings(300));
});

test("a decoder admits only canonical bytes: what it reads encodes back to exactly them", () => {
  hegel.test((tc) => {
    const { name, bytes } = drawn(tc);
    const changed = Array.from(bytes);
    const at = tc.draw(gs.integers({ minValue: 0, maxValue: bytes.length }));
    const byte = tc.draw(gs.integers({ minValue: 0, maxValue: 255 }));
    switch (tc.draw(gs.integers({ minValue: 0, maxValue: 2 }))) {
      case 0:
        if (at < bytes.length) changed[at] = byte;
        break;
      case 1:
        changed.splice(at, 0, byte);
        break;
      default:
        changed.length = at;
    }
    const message = Uint8Array.from(changed);
    let read: unknown;
    try {
      read = Codec.decode(name, message);
    } catch (error) {
      expect(String(error)).toMatch(/binding message|JSON/);
      return;
    }
    expect(Codec.encode(name, read as never)).toEqual(message);
  }, settings(300));
});

test("a safe integer's zigzag form round-trips at the edges of the safe range", () => {
  hegel.test((tc) => {
    const value = tc.draw(
      gs.oneOf(
        gs.integers({ minValue: Number.MIN_SAFE_INTEGER, maxValue: Number.MAX_SAFE_INTEGER }),
        gs.sampledFrom([0, -1, 63, -64, 64, -65, Number.MAX_SAFE_INTEGER, Number.MIN_SAFE_INTEGER]),
      ),
    );
    const out = new Writer();
    out.i64(value);
    const encoded = out.finish();
    const big = new Writer();
    big.bigint(BigInt(value));
    expect(encoded).toEqual(big.finish());
    const input = new Reader(encoded);
    expect(input.i64()).toBe(value);
    input.finish();
  }, settings(300));
});
