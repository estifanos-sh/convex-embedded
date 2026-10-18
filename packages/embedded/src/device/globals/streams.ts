import * as polyfill from "web-streams-polyfill";

import { named } from "./events/name";
import type { Globals } from "./globals";

/**
 * The Web Streams classes (`udf-runtime/src/06_streams.ts`): Convex's runtime imports
 * `web-streams-polyfill` 3.3, whose module defines each of its classes on the global object
 * (writable, configurable, not enumerable). The same package defines the same thirteen here.
 */
export class Streams {
  constructor(readonly globals: Globals) {}

  install(): void {
    const classes = {
      ReadableStream: polyfill.ReadableStream,
      ReadableStreamDefaultController: polyfill.ReadableStreamDefaultController,
      ReadableByteStreamController: polyfill.ReadableByteStreamController,
      ReadableStreamBYOBRequest: polyfill.ReadableStreamBYOBRequest,
      ReadableStreamDefaultReader: polyfill.ReadableStreamDefaultReader,
      ReadableStreamBYOBReader: polyfill.ReadableStreamBYOBReader,
      WritableStream: polyfill.WritableStream,
      WritableStreamDefaultController: polyfill.WritableStreamDefaultController,
      WritableStreamDefaultWriter: polyfill.WritableStreamDefaultWriter,
      ByteLengthQueuingStrategy: polyfill.ByteLengthQueuingStrategy,
      CountQueuingStrategy: polyfill.CountQueuingStrategy,
      TransformStream: polyfill.TransformStream,
      TransformStreamDefaultController: polyfill.TransformStreamDefaultController,
    };
    for (const [name, value] of Object.entries(classes)) {
      named(value, name);
      Object.defineProperty(globalThis, name, { value, writable: true, configurable: true });
    }
    // Convex's own hand-off of a stream to its deployment, kept on the prototype as Convex keeps
    // it (`06_streams.ts`): a byte stream of this stream's chunks.
    const persist = function (
      this: polyfill.ReadableStream<Uint8Array>,
    ): polyfill.ReadableStream<Uint8Array> {
      const reader = this.getReader();
      return new polyfill.ReadableStream<Uint8Array>({
        type: "bytes",
        async pull(controller) {
          for (;;) {
            const { value, done } = await reader.read();
            if (done) return controller.close();
            if (value.length > 0) return controller.enqueue(value);
          }
        },
      });
    };
    named(persist, "");
    Object.assign(polyfill.ReadableStream.prototype, { _persist: persist });
  }
}
