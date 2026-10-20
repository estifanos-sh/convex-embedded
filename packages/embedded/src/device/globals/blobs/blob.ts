import type { ReadableStream } from "web-streams-polyfill";

import { streams } from "../../chunks";

import { stringOf } from "./string";
import { named } from "../events/name";

/** What a `Blob` holds: bytes, a stream read once, or another blob. */
type Part = BlobReference | BlobStreamReference | Blob;

/** Bytes a blob holds, frozen at construction. */
class BlobReference {
  #data: ArrayBuffer;

  constructor(data: ArrayBuffer) {
    this.#data = data;
  }

  static fromUint8Array(data: Uint8Array): BlobReference {
    return new BlobReference(data.slice().buffer);
  }

  slice(start: number, end: number): BlobReference {
    return new BlobReference(this.#data.slice(start, end));
  }

  arrayBuffer(): ArrayBuffer {
    return this.#data.slice();
  }

  get size(): number {
    return this.#data.byteLength;
  }
}

/** A stream of a known size a blob reads once, as Convex's body and storage blobs are. */
class BlobStreamReference {
  _stream: ReadableStream<Uint8Array> | null;
  _size: number;

  constructor(stream: ReadableStream<Uint8Array>, size: number) {
    this._stream = stream;
    this._size = size;
  }

  slice(start: number, end: number): BlobStreamReference {
    if (this._stream === null) throw new TypeError("Can't re-read streaming Blob");
    const size = end - start;
    const [original, cut] = this._stream.tee();
    this._stream = original;
    const reader = cut.getReader();
    let read = 0;
    const sliced = new (streams().ReadableStream)<Uint8Array>({
      type: "bytes",
      async pull(controller) {
        for (;;) {
          const { value, done } = await reader.read();
          if (done || read >= end) return controller.close();
          const piece = value.slice(Math.max(0, start - read), end - read);
          read += value.length;
          if (piece.byteLength > 0) return controller.enqueue(piece);
        }
      },
    });
    return new BlobStreamReference(sliced, size);
  }

  stream(): ReadableStream<Uint8Array> {
    if (this._stream === null) throw new TypeError("Can't re-read streaming Blob");
    const stream = this._stream;
    this._stream = null;
    return stream;
  }

  get size(): number {
    return this._size;
  }
}

async function* chunks(parts: Part[]): AsyncGenerator<Uint8Array> {
  for (const part of parts) {
    if (part instanceof Blob) {
      yield* part.stream();
    } else if (part instanceof BlobReference) {
      yield new Uint8Array(part.arrayBuffer());
    } else {
      yield* part.stream();
    }
  }
}

const readable = (iterator: AsyncIterator<Uint8Array>): ReadableStream<Uint8Array> =>
  new (streams().ReadableStream)<Uint8Array>({
    type: "bytes",
    async pull(controller) {
      for (;;) {
        const { value, done } = await iterator.next();
        if (done === true) return controller.close();
        if (value.byteLength > 0) return controller.enqueue(value);
      }
    },
  });

/** Whether the `byteLength` getter of `prototype` accepts `input`: Convex's brand check. */
const branded = (prototype: object, input: unknown): boolean => {
  const getter: unknown = Reflect.get(
    Object.getOwnPropertyDescriptor(prototype, "byteLength") ?? {},
    "get",
  );
  if (typeof getter !== "function") return false;
  try {
    Reflect.apply(getter, input, []);
    return true;
  } catch {
    return false;
  }
};

const shared = (input: unknown): boolean =>
  typeof SharedArrayBuffer !== "undefined" && branded(SharedArrayBuffer.prototype, input);

/** A part as a blob keeps it (Convex's `convertBlobPart`): a blob or bytes as given, else text. */
export type BlobPart = Blob | ArrayBuffer | ArrayBufferView | string;

/** `input` as Convex's `convertBlobPart` converts a blob part. */
export const decodeBlobPart = (input: unknown): BlobPart => {
  if (input instanceof Blob || input instanceof ArrayBuffer) return input;
  if (ArrayBuffer.isView(input)) {
    if (shared(input.buffer)) {
      throw new TypeError("An ArrayBufferView backed by a SharedArrayBuffer is not allowed");
    }
    return input;
  }
  if (shared(input)) throw new TypeError("A SharedArrayBuffer is not allowed");
  return stringOf(input);
};

/** `input` as Convex's `convertBlobParts` reads a sequence of parts: through its iterator. */
const decodeBlobParts = (input: unknown): BlobPart[] => {
  if (input === null || (typeof input !== "object" && typeof input !== "function")) {
    throw new TypeError("Blob parts must be a sequence");
  }
  const method: unknown = Reflect.get(input, Symbol.iterator);
  if (typeof method !== "function") throw new TypeError("r is not iterable");
  const iterator: unknown = Reflect.apply(method, input, []);
  const next: unknown =
    typeof iterator === "object" && iterator !== null ? Reflect.get(iterator, "next") : undefined;
  if (typeof next !== "function")
    throw new TypeError("Result of the Symbol.iterator method is not an object");
  const parts: BlobPart[] = [];
  for (;;) {
    const step: unknown = Reflect.apply(next, iterator, []);
    if (typeof step !== "object" || step === null) {
      throw new TypeError(`Iterator result ${String(step)} is not an object`);
    }
    if (Reflect.get(step, "done")) return parts;
    parts.push(decodeBlobPart(Reflect.get(step, "value")));
  }
};

const PRINTABLE = /^[\x20-\x7E]*$/;

/** The DOM's `Blob` as Convex's runtime defines it (`udf-runtime/src/09_file.ts`). */
export class Blob {
  _parts: Part[];
  _size: number;
  _type: string;

  constructor(blobParts?: unknown, options?: unknown) {
    const parts = blobParts === undefined ? [] : decodeBlobParts(blobParts);
    if (
      options !== null &&
      options !== undefined &&
      typeof options !== "object" &&
      typeof options !== "function"
    ) {
      throw new TypeError("Blob options must be an object");
    }
    const field = (name: string): unknown =>
      options === null || options === undefined ? undefined : Reflect.get(options, name);
    const declared = field("endings");
    const endings = declared === undefined ? "transparent" : stringOf(declared);
    if (endings !== "transparent" && endings !== "native") {
      throw new TypeError(`'${endings}' is not a valid value for enumeration EndingType`);
    }
    const typed = field("type");
    const type = typed === undefined ? "" : stringOf(typed);
    const processed = Blob._processBlobParts(parts, endings);
    this._parts = processed.parts;
    this._size = processed.size;
    this._type = Blob._normalizeType(type);
  }

  get size(): number {
    return this._size;
  }

  get type(): string {
    return this._type;
  }

  slice(start?: number, end?: number, contentType?: unknown): Blob {
    const size = this.size;
    let from =
      start === undefined ? 0 : start < 0 ? Math.max(size + start, 0) : Math.min(start, size);
    let to = end === undefined ? size : end < 0 ? Math.max(size + end, 0) : Math.min(end, size);
    const span = Math.max(to - from, 0);
    const kept: Part[] = [];
    let added = 0;
    for (const part of this._parts) {
      if (added >= span) break;
      const length = part.size;
      if (from && length <= from) {
        from -= length;
        to -= length;
      } else {
        const chunk = part.slice(from, Math.min(part.size, to));
        added += chunk.size;
        to -= part.size;
        kept.push(chunk);
        from = 0;
      }
    }
    const type = contentType === undefined ? "" : Blob._normalizeType(stringOf(contentType));
    const blob = new Blob([], { type });
    blob._parts = kept;
    blob._size = span;
    return blob;
  }

  async text(): Promise<string> {
    const decoder = new TextDecoder();
    return this.arrayBuffer().then((array) => decoder.decode(array));
  }

  async arrayBuffer(): Promise<ArrayBuffer> {
    const bytes = new Uint8Array(this._size);
    const parts = chunks(this._parts);
    let offset = 0;
    for (;;) {
      const { value, done } = await parts.next();
      if (done === true) break;
      if (value.byteLength > 0) {
        bytes.set(value, offset);
        offset += value.byteLength;
      }
    }
    return bytes.buffer;
  }

  stream(): ReadableStream<Uint8Array> {
    return readable(chunks(this._parts));
  }

  // https://w3c.github.io/FileAPI/#process-blob-parts
  static _processBlobParts(parts: BlobPart[], endings: string): { parts: Part[]; size: number } {
    const processed: Part[] = [];
    let size = 0;
    for (const part of parts) {
      if (part instanceof Blob) {
        size += part.size;
        processed.push(part);
        continue;
      }
      let bytes: Uint8Array;
      if (typeof part === "string") {
        bytes = new TextEncoder().encode(
          endings === "native" ? part.replace(/\r\n?/g, "\n") : part,
        );
      } else if (ArrayBuffer.isView(part)) {
        bytes = new Uint8Array(part.buffer, part.byteOffset, part.byteLength);
      } else {
        bytes = new Uint8Array(part);
      }
      size += bytes.byteLength;
      processed.push(BlobReference.fromUint8Array(bytes));
    }
    return { parts: processed, size };
  }

  static _normalizeType(type: string): string {
    return (!type || !PRINTABLE.test(type) ? "" : type).toLowerCase();
  }

  /** A blob of `size` bytes `stream` yields, locked at once as Convex locks a body it reads. */
  static fromStream(stream: ReadableStream<Uint8Array>, size: number, type?: string): Blob {
    const blob = new Blob([], { type });
    blob._parts = [new BlobStreamReference(readable(stream[Symbol.asyncIterator]()), size)];
    blob._size = size;
    return blob;
  }

  inspect(): string {
    return `Blob { size: ${this.size}, type: "${this.type}" }`;
  }
}

Object.defineProperty(Blob.prototype, Symbol.toStringTag, {
  value: "Blob",
  enumerable: false,
  writable: false,
  configurable: true,
});

named(Blob, "Blob");
named(BlobReference, "BlobReference");
named(BlobStreamReference, "BlobStreamReference");
