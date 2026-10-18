// A real wasm-bindgen module (`wasm_counter.load.ts`), imported through the bundler's `.wasm`
// import: strings, slices and bigints through linear memory, an externref table, a class, a
// JavaScript callback, an error result and a panic.
import { queryGeneric } from "convex/server";

import { caught, each } from "./lib.ts";
import "./wasm_counter.node.ts";
import * as bindgen from "./wasm_counter.load.ts";

/** A value of any type, for a row that hands the JS API what its types refuse. */
const loose = (value: unknown): any => value;

const rows = (probes: (m: typeof bindgen) => Array<() => unknown>) => each(probes(bindgen));

export const strings = queryGeneric({
  args: {},
  handler: () =>
    rows((m) => [
      () => m.greet("device"),
      () => m.greet("ünïcødé ✓"),
      () => m.repeat("ab", 3),
      () => m.repeat("xyz", 400_000).length,
      () => m.greet("after growth"),
    ]),
});

export const numbers = queryGeneric({
  args: {},
  handler: () =>
    rows((m) => [
      () => m.checksum(new Uint8Array([1, 2, 3])),
      () => m.checksum(new Uint8Array(3_000_000).fill(7)),
      () => String(m.big(2n ** 64n - 1n)),
      () => String(m.big(5n)),
      () => m.biggest(new Float64Array([3, -1, 9.5, 2])),
      () => m.big(loose(5)),
    ]),
});

export const errors = queryGeneric({
  args: {},
  handler: () =>
    rows((m) => [
      () => m.parse(" 42 "),
      () => m.parse("forty"),
      () => {
        try {
          m.parse("x");
          return "parsed";
        } catch (error) {
          return [error instanceof Error, caught(error)];
        }
      },
      () => m.fail("boom"),
      () => m.greet("still running"),
      () => typeof m.initAsync,
    ]),
});

export const classes = queryGeneric({
  args: {},
  handler: () =>
    rows((m) => [
      () => {
        const counter = new m.Counter("c");
        counter.bump(2);
        counter.bump(3);
        const label = counter.label;
        counter.free();
        return label;
      },
      () => m.call((x: number) => x * 7, 6),
      () => m.call(loose({ call: (_: unknown, x: number) => x - 1 }), 6),
      () =>
        m.call(() => {
          throw new RangeError("inside");
        }, 1),
    ]),
});
