// docs/spec/runtime/engine.yaml, Gate
import { each, query } from "./lib.ts";

const CLASSES = [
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
];

const drain = async <T>(stream: ReadableStream<T>): Promise<T[]> => {
  const reader = stream.getReader();
  const out: T[] = [];
  for (;;) {
    const { value, done } = await reader.read();
    if (done) return out;
    out.push(value);
  }
};

export const globals = query(() =>
  each([
    () =>
      CLASSES.map((name) => {
        const descriptor = Object.getOwnPropertyDescriptor(globalThis, name);
        const value: unknown = descriptor?.value;
        return [
          name,
          typeof value,
          typeof value === "function" ? value.name : null,
          descriptor?.writable,
          descriptor?.enumerable,
          descriptor?.configurable,
        ];
      }),
    () =>
      [
        Event,
        EventTarget,
        AbortController,
        AbortSignal,
        Blob,
        File,
        FormData,
        Headers,
        Request,
        Response,
        fetch,
      ].map((value) => [value.name, value.length]),
    () => Object.prototype.toString.call(new ReadableStream()),
    () => {
      const keys: string[] = [];
      for (const key in new ReadableStream()) keys.push(key);
      return keys;
    },
  ]),
);

export const readable = query(() =>
  each([
    async () => {
      const stream = new ReadableStream({
        start(controller) {
          controller.enqueue("a");
          controller.enqueue("b");
          controller.close();
        },
      });
      return [stream.locked, await drain(stream), stream.locked];
    },
    async () => {
      let n = 0;
      const stream = new ReadableStream<number>({
        pull(controller) {
          n += 1;
          if (n > 3) controller.close();
          else controller.enqueue(n);
        },
      });
      return drain(stream);
    },
    async () => {
      const stream = new ReadableStream({
        start(controller) {
          controller.error(new TypeError("broken"));
        },
      });
      return drain(stream);
    },
    async () => {
      const stream = new ReadableStream({
        start(controller) {
          controller.enqueue(1);
          controller.close();
        },
      });
      const [left, right] = stream.tee();
      return [stream.locked, await drain(left), await drain(right)];
    },
    async () => {
      const stream = new ReadableStream();
      stream.getReader();
      return stream.getReader();
    },
    async () => {
      const out: unknown[] = [];
      const stream = new ReadableStream({
        start(controller) {
          controller.enqueue("x");
          controller.enqueue("y");
          controller.close();
        },
      });
      for await (const chunk of stream as unknown as AsyncIterable<string>) out.push(chunk);
      return out;
    },
    async () => {
      const reasons: unknown[] = [];
      const stream = new ReadableStream({ cancel: (reason) => void reasons.push(reason) });
      await stream.cancel("stop");
      return reasons;
    },
    () => new ReadableStream({ type: "weird" as unknown as undefined }),
  ]),
);

export const bytes = query(() =>
  each([
    async () => {
      const stream = new ReadableStream({
        type: "bytes",
        start(controller) {
          controller.enqueue(new Uint8Array([1, 2, 3, 4]));
          controller.close();
        },
      });
      const reader = stream.getReader({ mode: "byob" });
      const first = await reader.read(new Uint8Array(2));
      const second = await reader.read(new Uint8Array(4));
      return [[...(first.value ?? [])], [...(second.value ?? [])], second.done];
    },
    () => new ReadableStream().getReader({ mode: "byob" }),
  ]),
);

export const writable = query(() =>
  each([
    async () => {
      const written: unknown[] = [];
      const stream = new WritableStream({
        write: (chunk) => void written.push(chunk),
        close: () => void written.push("closed"),
      });
      const writer = stream.getWriter();
      await writer.write("one");
      await writer.write("two");
      await writer.close();
      return [written, stream.locked, writer.desiredSize];
    },
    async () => {
      const stream = new WritableStream({
        write() {
          throw new RangeError("refused");
        },
      });
      const writer = stream.getWriter();
      return writer.write("x");
    },
    async () => {
      const written: unknown[] = [];
      await new ReadableStream({
        start(controller) {
          controller.enqueue(1);
          controller.enqueue(2);
          controller.close();
        },
      }).pipeTo(new WritableStream({ write: (chunk) => void written.push(chunk) }));
      return written;
    },
    async () => {
      const controller = new AbortController();
      controller.abort("halt");
      return new ReadableStream().pipeTo(new WritableStream(), { signal: controller.signal });
    },
  ]),
);

export const transforms = query(() =>
  each([
    async () => {
      const upper = new TransformStream<string, string>({
        transform(chunk, controller) {
          controller.enqueue(chunk.toUpperCase());
        },
        flush(controller) {
          controller.enqueue("!");
        },
      });
      const source = new ReadableStream<string>({
        start(controller) {
          controller.enqueue("ab");
          controller.enqueue("cd");
          controller.close();
        },
      });
      return drain(source.pipeThrough(upper));
    },
    () => {
      const strategy = new CountQueuingStrategy({ highWaterMark: 3 });
      const bytes = new ByteLengthQueuingStrategy({ highWaterMark: 8 });
      return [
        strategy.highWaterMark,
        strategy.size("x"),
        bytes.highWaterMark,
        bytes.size(new Uint8Array(5)),
      ];
    },
    () => new CountQueuingStrategy(undefined as unknown as QueuingStrategyInit),
  ]),
);

export const transformWriteReleasedByReadThenCancelled = query(async () => {
  const stream = new TransformStream<string, string>({
    transform(chunk, controller) {
      controller.enqueue(chunk);
    },
  });
  const writer = stream.writable.getWriter();
  const reader = stream.readable.getReader();
  const first = writer.write("a");
  const read = await reader.read();
  await first;
  const write = writer.write("b");
  void reader.read();
  void reader.cancel("stop");
  return [
    read,
    await write.then(
      () => "resolved",
      (error: unknown) => `rejected ${String(error)}`,
    ),
    await writer.closed.then(
      () => "closed",
      (error: unknown) => `closed rejected ${String(error)}`,
    ),
  ];
});

const aborted = (error: unknown) =>
  error instanceof Error
    ? [
        error instanceof DOMException,
        Object.prototype.toString.call(error),
        Object.getPrototypeOf(error) === DOMException.prototype,
        error.name,
        error.message,
        Reflect.get(error, "code"),
      ]
    : String(error);

export const pipeToAborted = query(() =>
  each([
    async () => {
      const controller = new AbortController();
      controller.abort();
      try {
        await new ReadableStream().pipeTo(new WritableStream(), { signal: controller.signal });
        return "piped";
      } catch (error) {
        return aborted(error);
      }
    },
    async () => {
      const signal = {
        aborted: true,
        reason: undefined,
        addEventListener: () => undefined,
        removeEventListener: () => undefined,
      } as unknown as AbortSignal;
      try {
        await new ReadableStream().pipeTo(new WritableStream(), { signal });
        return "piped";
      } catch (error) {
        return aborted(error);
      }
    },
  ]),
);
