import type { Globals } from "./globals";
import type { Chunked } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Chunked} */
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
