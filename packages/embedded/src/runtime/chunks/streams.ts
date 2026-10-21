import * as polyfill from "web-streams-polyfill/ponyfill/es2018";

import { named } from "../globals/events/name";

// The Web Streams classes Convex's runtime defines on the global object
// (`udf-runtime/src/06_streams.ts`, `web-streams-polyfill` 3.3), each a lazy global the shim
// defines (`globals/streams.ts`) whose first read evaluates this chunk. The ponyfill, not the
// polyfill: the polyfill's evaluation defines the same globals, which would read them again.
// Its ES2018 build: the package's default entry is an ES5 UMD that QuickJS-ng runs slower and
// compiles larger.
export const {
  ReadableStream,
  ReadableStreamDefaultController,
  ReadableByteStreamController,
  ReadableStreamBYOBRequest,
  ReadableStreamDefaultReader,
  ReadableStreamBYOBReader,
  WritableStream,
  WritableStreamDefaultController,
  WritableStreamDefaultWriter,
  ByteLengthQueuingStrategy,
  CountQueuingStrategy,
  TransformStream,
  TransformStreamDefaultController,
} = polyfill;

for (const [name, value] of Object.entries({
  ReadableStream,
  ReadableStreamDefaultController,
  ReadableByteStreamController,
  ReadableStreamBYOBRequest,
  ReadableStreamDefaultReader,
  ReadableStreamBYOBReader,
  WritableStream,
  WritableStreamDefaultController,
  WritableStreamDefaultWriter,
  ByteLengthQueuingStrategy,
  CountQueuingStrategy,
  TransformStream,
  TransformStreamDefaultController,
})) {
  named(value, name);
}

// Convex's own hand-off of a stream to its deployment, kept on the prototype as Convex keeps it
// (`06_streams.ts`): a byte stream of this stream's chunks.
const persist = function (
  this: polyfill.ReadableStream<Uint8Array>,
): polyfill.ReadableStream<Uint8Array> {
  const reader = this.getReader();
  return new ReadableStream<Uint8Array>({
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
Object.assign(ReadableStream.prototype, { _persist: persist });
