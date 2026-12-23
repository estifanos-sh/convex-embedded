import type * as Errors from "./chunks/errors";
import type * as Inspect from "./chunks/inspect";
import type { ReadableStream } from "web-streams-polyfill";

import type * as Streams from "./chunks/streams";

import { globals } from "./installed";
import type { Embedded } from "../../../../docs/spec/errors/names.yaml";
import type { Chunked } from "../../../../docs/spec/runtime/shim.yaml";
import type { Unreturned } from "../../../../docs/spec/sync/pages.yaml";

// docs/spec/runtime/shim.yaml, Installed
const native = (): NativeShim => globals.engine.natives.shim;

/** {@link Chunked} */
export const streams = (): typeof Streams => native().chunk("streams");

/** {@link Chunked} */
export const readable = (input: unknown): ReadableStream<Uint8Array> | undefined => {
  const held = native().held("streams");
  return held !== undefined && input instanceof held.ReadableStream ? input : undefined;
};

/** {@link Chunked} */
export const inspect = (...args: Parameters<typeof Inspect.default>): string =>
  native()
    .chunk("inspect")
    .default(...args);

/** {@link Embedded} */
export const errors = (): typeof Errors => native().chunk("errors");

/** {@link Chunked} */
export interface NativeShim {
  chunk(name: "errors"): typeof Errors;
  chunk(name: "streams"): typeof Streams;
  chunk(name: "inspect"): typeof Inspect;
  /** {@link Chunked} */
  held(name: "streams"): typeof Streams | undefined;
  /** {@link Chunked} */
  lazy(object: object, chunk: "streams", names: readonly string[]): void;
  /** {@link Unreturned} */
  read(row: object, root: string): readonly [unknown] | null;
  /** {@link Unreturned} */
  roots(row: object): readonly string[] | null;
}
