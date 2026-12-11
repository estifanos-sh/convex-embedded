import * as polyfill from "web-streams-polyfill/ponyfill/es2018";

import { named } from "../globals/events/name";

// docs/spec/runtime/shim.yaml, Chunked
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

// docs/spec/runtime/shim.yaml, Chunked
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
