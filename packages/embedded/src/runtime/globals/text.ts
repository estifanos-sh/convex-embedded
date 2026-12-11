import type { ReadableStream, TransformStream, WritableStream } from "web-streams-polyfill";

import { inspect, streams } from "../chunks";

import type { NativeText } from "../engine";
import type { Globals } from "./globals";
import { opString } from "./text/serde";
import type { Encoded } from "../../../../../docs/spec/runtime/shim.yaml";

/** {@link Encoded} */
export class Codec {
  constructor(readonly globals: Globals) {}

  install(): void {
    const native: NativeText = this.globals.engine.natives.text;

    class TextEncoder {
      get encoding(): string {
        return "utf-8";
      }

      encode(text: unknown = ""): Uint8Array {
        return native.encode(opString(stringify(text)));
      }

      encodeInto(input: unknown, dest: unknown): { read: number; written: number } {
        if (!(dest instanceof Uint8Array)) {
          throw new TypeError(
            "Failed to execute 'encodeInto' on 'TextEncoder': parameter 2 is not of type 'Uint8Array'.",
          );
        }
        const space = dest.length;
        const { bytes, read, written } = native.into(opString(input), space);
        // docs/spec/runtime/shim.yaml, Encoded
        const capacity =
          typeof typedLength === "function" ? Reflect.apply(typedLength, dest, []) : space;
        if (bytes.length > capacity) {
          throw new RangeError("offset is out of bounds");
        }
        dest.set(bytes, 0);
        return { read, written };
      }
    }

    class TextDecoder {
      #encoding: string;
      #fatal: boolean;
      #ignoreBOM: boolean;
      #decoder: object | null;

      constructor(label: unknown = "utf-8", options: TextDecoderOptions = {}) {
        const name = opString(label);
        const encoding = native.label(name);
        if (encoding === null) {
          throw new RangeError(`The encoding label provided ('${name}') is invalid.`);
        }
        this.#encoding = encoding;
        this.#fatal = !!options.fatal;
        this.#ignoreBOM = !!options.ignoreBOM;
        this.#decoder = null;
      }

      get encoding(): string {
        return this.#encoding;
      }

      get fatal(): boolean {
        return this.#fatal;
      }

      get ignoreBOM(): boolean {
        return this.#ignoreBOM;
      }

      decode(buffer?: unknown, options?: { stream?: boolean }): string {
        if (buffer === undefined) return "";
        let stream = false;
        if (options !== undefined) stream = options.stream ?? false;
        try {
          if (!stream && this.#decoder === null) {
            return native.decode(copy(buffer), this.encoding, this.fatal, this.ignoreBOM);
          }
          if (this.#decoder === null) {
            this.#decoder = native.decoder(this.#encoding, this.#fatal, this.#ignoreBOM);
          }
          return native.stream(copy(buffer), this.#decoder, stream);
        } finally {
          if (!stream) this.#decoder = null;
        }
      }
    }

    // docs/spec/runtime/shim.yaml, Encoded
    const { atob, btoa } = {
      atob(this: void, encoded: unknown): string {
        if (arguments.length === 0) throw new TypeError('The "input" argument must be specified');
        const { decoded, error } = native.atob(String(encoded));
        if (error !== undefined) {
          throw new DOMException(`Failed to execute 'atob': ${error}`, "InvalidCharacterError");
        }
        return decoded ?? "";
      },
      btoa(this: void, text: unknown): string {
        if (arguments.length === 0) throw new TypeError('The "input" argument must be specified');
        const { encoded, error } = native.btoa(String(text));
        if (error !== undefined) {
          throw new DOMException(`Failed to execute 'btoa': ${error}`, "InvalidCharacterError");
        }
        return encoded ?? "";
      },
    };

    class TextDecoderStream {
      #decoder: TextDecoder;
      #transform: TransformStream<unknown, string>;

      constructor(label: unknown = "utf-8", options: TextDecoderOptions = {}) {
        this.#decoder = new TextDecoder(String(label), options);
        this.#transform = new (streams().TransformStream)<unknown, string>({
          transform: (chunk, controller) => {
            try {
              const decoded = this.#decoder.decode(chunk, { stream: true });
              if (decoded) controller.enqueue(decoded);
              return Promise.resolve();
            } catch (error) {
              return Promise.reject(error);
            }
          },
          // docs/spec/runtime/shim.yaml, Encoded
          flush: (controller) => {
            try {
              const final = this.#decoder.decode();
              if (final) controller.enqueue(final);
              return Promise.resolve();
            } catch (error) {
              return Promise.reject(error);
            }
          },
          cancel: () => {
            try {
              this.#decoder.decode();
              return Promise.resolve();
            } catch (error) {
              return Promise.reject(error);
            }
          },
        });
      }

      get encoding(): string {
        return this.#decoder.encoding;
      }

      get fatal(): boolean {
        return this.#decoder.fatal;
      }

      get ignoreBOM(): boolean {
        return this.#decoder.ignoreBOM;
      }

      get readable(): ReadableStream<string> {
        return this.#transform.readable;
      }

      get writable(): WritableStream<unknown> {
        return this.#transform.writable;
      }

      inspect(): string {
        const properties = {
          encoding: this.encoding,
          fatal: this.fatal,
          ignoreBOM: this.ignoreBOM,
          readable: this.readable,
          writable: this.writable,
        };
        return `TextDecoderStream ${inspect(properties)}`;
      }
    }

    class TextEncoderStream {
      #pendingHighSurrogate: string | null = null;
      #transform: TransformStream<string, Uint8Array>;

      constructor() {
        this.#transform = new (streams().TransformStream)<string, Uint8Array>({
          transform: (chunk, controller) => {
            try {
              if (chunk === "") return Promise.resolve();
              let text = chunk;
              if (this.#pendingHighSurrogate !== null) text = this.#pendingHighSurrogate + text;
              const last = text.charCodeAt(text.length - 1);
              if (last >= 0xd800 && last <= 0xdbff) {
                this.#pendingHighSurrogate = text.slice(-1);
                text = text.slice(0, -1);
              } else {
                this.#pendingHighSurrogate = null;
              }
              if (text) controller.enqueue(native.encode(text));
              return Promise.resolve();
            } catch (error) {
              return Promise.reject(error);
            }
          },
          flush: (controller) => {
            try {
              if (this.#pendingHighSurrogate !== null) {
                controller.enqueue(new Uint8Array([0xef, 0xbf, 0xbd]));
              }
              return Promise.resolve();
            } catch (error) {
              return Promise.reject(error);
            }
          },
        });
      }

      get encoding(): string {
        return "utf-8";
      }

      get readable(): ReadableStream<Uint8Array> {
        return this.#transform.readable;
      }

      get writable(): WritableStream<string> {
        return this.#transform.writable;
      }

      inspect(): string {
        const properties = {
          encoding: this.encoding,
          readable: this.readable,
          writable: this.writable,
        };
        return `TextEncoderStream ${inspect(properties)}`;
      }
    }

    tag(TextEncoder, "TextEncoder");
    tag(TextDecoder, "TextDecoder");
    tag(TextDecoderStream, "TextDecoderStream");
    tag(TextEncoderStream, "TextEncoderStream");
    const global = globalThis;
    // docs/spec/runtime/shim.yaml, Encoded
    const defined = { atob, btoa, TextEncoder, TextDecoder, TextDecoderStream, TextEncoderStream };
    for (const [name, value] of Object.entries(defined)) {
      Reflect.deleteProperty(global, name);
      Object.defineProperty(global, name, {
        value,
        writable: true,
        enumerable: true,
        configurable: true,
      });
    }
  }
}

/** {@link Encoded} */
const stringify = (text: unknown): unknown => {
  if (typeof text === "string") return text;
  if (text === null || text === undefined) {
    throw new TypeError(`Cannot read properties of ${String(text)} (reading 'toString')`);
  }
  const method: unknown = Reflect.get(Object(text), "toString", text);
  // docs/spec/runtime/shim.yaml, Encoded
  if (typeof method !== "function") throw new TypeError("t.toString is not a function");
  return Reflect.apply(method, text, []);
};

const typedLength: unknown = Reflect.get(
  Object.getOwnPropertyDescriptor(Object.getPrototypeOf(Uint8Array.prototype), "length") ?? {},
  "get",
);

const detachedGetter: unknown = Reflect.get(
  Object.getOwnPropertyDescriptor(ArrayBuffer.prototype, "detached") ?? {},
  "get",
);

/** {@link Encoded} */
const attached = (buffer: unknown): void => {
  if (typeof detachedGetter !== "function") return;
  let detached: unknown = false;
  try {
    detached = Reflect.apply(detachedGetter, buffer, []);
  } catch {
    return;
  }
  if (detached === true) {
    throw new TypeError("Cannot perform Construct on a detached ArrayBuffer");
  }
};

/** {@link Encoded} */
const copy = (input: unknown): Uint8Array => {
  if (ArrayBuffer.isView(input)) {
    attached(input.buffer);
    return new Uint8Array(input.buffer, input.byteOffset, input.byteLength).slice();
  }
  if (input === null) {
    throw new TypeError("Cannot read properties of null (reading 'byteLength')");
  }
  const length: unknown = Reflect.get(Object(input), "byteLength", input);
  attached(input);
  const view: Uint8Array = Reflect.construct(Uint8Array, [input, 0, length]);
  return view.slice();
};

/** {@link Encoded} */
const tag = (constructor: { prototype: object }, name: string): void => {
  Object.defineProperty(constructor, "name", { value: name });
  Object.defineProperty(constructor.prototype, Symbol.toStringTag, {
    value: name,
    enumerable: false,
    writable: false,
    configurable: true,
  });
};
