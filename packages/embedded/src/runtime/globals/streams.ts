import type { Globals } from "./globals";

/**
 * The Web Streams classes (`udf-runtime/src/06_streams.ts`): Convex's runtime imports
 * `web-streams-polyfill` 3.3, whose module defines each of its classes on the global object
 * (writable, configurable, not enumerable). The same package defines the same thirteen here, each
 * a global whose first read evaluates the polyfill's chunk (`../chunks/streams.ts`).
 */
export class Streams {
  constructor(readonly globals: Globals) {}

  install(): void {
    this.globals.engine.natives.shim.lazy(globalThis, "streams", [
      "ReadableStream",
      "ReadableStreamDefaultController",
      "ReadableByteStreamController",
      "ReadableStreamBYOBRequest",
      "ReadableStreamDefaultReader",
      "ReadableStreamBYOBReader",
      "WritableStream",
      "WritableStreamDefaultController",
      "WritableStreamDefaultWriter",
      "ByteLengthQueuingStrategy",
      "CountQueuingStrategy",
      "TransformStream",
      "TransformStreamDefaultController",
    ]);
  }
}
