import type * as Inspect from "./chunks/inspect";
import type { ReadableStream } from "web-streams-polyfill";

import type * as Streams from "./chunks/streams";

import { globals } from "./installed";

// `./installed` imports every global, so this module evaluates before it constructs the engine;
// each chunk is first reached by a call, after it has.
const native = (): NativeShim => globals.engine.natives.shim;

/** `web-streams-polyfill`'s classes, its chunk evaluated on this first call. */
export const streams = (): typeof Streams => native().chunk("streams");

/**
 * `input` when it is the polyfill's `ReadableStream`, without evaluating its chunk: before the
 * chunk evaluates, no stream exists.
 */
export const readable = (input: unknown): ReadableStream<Uint8Array> | undefined => {
  const held = native().held("streams");
  return held !== undefined && input instanceof held.ReadableStream ? input : undefined;
};

/** `object-inspect`, its chunk evaluated on this first call. */
export const inspect = (...args: Parameters<typeof Inspect.default>): string =>
  native()
    .chunk("inspect")
    .default(...args);

/**
 * `__native.shim` (`crates/runtime/src/native/shim.rs`): the shim's chunks, modules Convex's runtime
 * imports at startup that a device evaluates when they are first reached.
 */
export interface NativeShim {
  chunk(name: "streams"): typeof Streams;
  chunk(name: "inspect"): typeof Inspect;
  /** A chunk's namespace once it has evaluated, without evaluating it. */
  held(name: "streams"): typeof Streams | undefined;
  /** Each of `names` a global whose first read evaluates `chunk` and answers its export. */
  lazy(object: object, chunk: "streams", names: readonly string[]): void;
}
