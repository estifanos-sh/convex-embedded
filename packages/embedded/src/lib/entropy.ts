import { Hex } from "./digest";
import { EmbeddedInvalidArgumentError } from "./error";
import type { Drawn } from "../../../../docs/spec/runtime/globals.yaml";

const INTEGER_VIEWS = new Set([
  "Int8Array",
  "Uint8Array",
  "Uint8ClampedArray",
  "Int16Array",
  "Uint16Array",
  "Int32Array",
  "Uint32Array",
  "BigInt64Array",
  "BigUint64Array",
]);

function rejectFill(message: string, name: string): never {
  if (typeof DOMException === "function") throw new DOMException(message, name);
  const error = new EmbeddedInvalidArgumentError(message);
  error.name = name;
  throw error;
}

/** {@link Drawn} */
export class EntropyStream {
  constructor(public state: number) {}

  /** {@link Drawn} */
  static seeded(this: void, seed: string): EntropyStream {
    let state = 2_166_136_261;
    for (let index = 0; index < seed.length; index += 1) {
      state = Math.imul(state ^ seed.charCodeAt(index), 16_777_619);
    }
    return new EntropyStream(state >>> 0);
  }

  word(): number {
    this.state = (this.state + 0x6d2b79f5) >>> 0;
    let value = this.state;
    value = Math.imul(value ^ (value >>> 15), value | 1);
    value ^= value + Math.imul(value ^ (value >>> 7), value | 61);
    return (value ^ (value >>> 14)) >>> 0;
  }

  random(): number {
    return this.word() / 4_294_967_296;
  }

  uuid(): `${string}-${string}-${string}-${string}-${string}` {
    const b = this.#bytes(16);
    b[6] = (b[6] & 0x0f) | 0x40;
    b[8] = (b[8] & 0x3f) | 0x80;
    const hex = Hex.encode(b);
    return `${hex.slice(0, 8)}-${hex.slice(8, 12)}-${hex.slice(12, 16)}-${hex.slice(16, 20)}-${hex.slice(20)}`;
  }

  fill<T extends ArrayBufferView>(view: T): T {
    if (!INTEGER_VIEWS.has(view?.constructor?.name ?? "")) {
      rejectFill("The data argument must be an integer-type TypedArray", "TypeMismatchError");
    }
    if (view.byteLength > 65_536) {
      rejectFill("The requested length exceeds 65,536 bytes", "QuotaExceededError");
    }
    new Uint8Array(view.buffer, view.byteOffset, view.byteLength).set(this.#bytes(view.byteLength));
    return view;
  }

  #bytes(length: number): Uint8Array {
    const out = new Uint8Array(length);
    for (let index = 0; index < length; index += 4) {
      const value = this.word();
      out[index] = value & 0xff;
      if (index + 1 < length) out[index + 1] = (value >>> 8) & 0xff;
      if (index + 2 < length) out[index + 2] = (value >>> 16) & 0xff;
      if (index + 3 < length) out[index + 3] = (value >>> 24) & 0xff;
    }
    return out;
  }
}

export async function withEntropy<T>(
  mutationTime: number,
  stream: EntropyStream,
  run: () => T | Promise<T>,
): Promise<T> {
  const realNow = Date.now;
  const realRandom = Math.random;
  const crypto = globalThis.crypto;
  // docs/spec/runtime/globals.yaml, Drawn
  const uuid = crypto ? Object.getOwnPropertyDescriptor(crypto, "randomUUID") : undefined;
  const fill = crypto ? Object.getOwnPropertyDescriptor(crypto, "getRandomValues") : undefined;
  const realDate = Date;
  const dateDescriptor = Object.getOwnPropertyDescriptor(globalThis, "Date");
  const frozen = Math.trunc(mutationTime);
  Date.now = () => frozen;
  // docs/spec/runtime/globals.yaml, Drawn
  globalThis.Date = new Proxy(realDate, {
    construct: (target, args) => Reflect.construct(target, args.length === 0 ? [frozen] : args),
    apply: (target) => new target(frozen).toString(),
  });
  Math.random = () => stream.random();
  if (crypto) {
    crypto.randomUUID = () => stream.uuid();
    crypto.getRandomValues = (view) => (view === null ? view : stream.fill(view));
  }
  try {
    return await run();
  } finally {
    if (dateDescriptor) Object.defineProperty(globalThis, "Date", dateDescriptor);
    realDate.now = realNow;
    Math.random = realRandom;
    if (crypto) {
      if (uuid) Object.defineProperty(crypto, "randomUUID", uuid);
      else Reflect.deleteProperty(crypto, "randomUUID");
      if (fill) Object.defineProperty(crypto, "getRandomValues", fill);
      else Reflect.deleteProperty(crypto, "getRandomValues");
    }
  }
}
